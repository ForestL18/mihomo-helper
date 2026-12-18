// Node 20+ / Electron main process. Run from a packaged host that owns the core.
import { spawn, execFileSync } from 'node:child_process'
import { randomBytes, createHmac, timingSafeEqual } from 'node:crypto'
import { createConnection } from 'node:net'
import { createInterface } from 'node:readline'
import { once } from 'node:events'
import { strict as assert } from 'node:assert'

const frame = (obj) => JSON.stringify(obj) + '\n'
export function prepare(helper, pid, appId, tray) {
  const stamp = execFileSync(helper, ['inspect', String(pid)], {
    windowsHide: true,
    encoding: 'utf8',
    timeout: 5000,
  }).trim()
  assert.match(stamp, /^[0-9a-f]{16}$/)
  return {
    version: 1,
    type: 'hello',
    sessionId: randomBytes(16).toString('hex'),
    appId,
    core: { pid, stamp },
    tray,
  }
}

function verify(message, session, type) {
  assert.equal(message.version, 1)
  assert.equal(message.type, type)
  if (message.sessionId !== session.sessionId) throw new Error('session mismatch')
  assert.equal(message.appId, session.appId)
  assert.equal(message.helperPid, session.helperPid)
  assert.deepEqual(message.core, session.core)
}

// Call persist before COMMIT, so recovery can query STATUS after a lost reply.
export async function handoff(helper, hello, persist) {
  const child = spawn(helper, ['serve'], {
    detached: true,
    windowsHide: true,
    stdio: ['pipe', 'pipe', 'ignore'],
  })
  const { appId, sessionId, core } = hello
  const session = { appId, sessionId, core, helperPid: child.pid }
  const input = createInterface({ input: child.stdout })
  const lines = input[Symbol.asyncIterator]()
  let committed = false
  let timer
  const failure = new Promise((_, reject) => {
    child.once('error', reject)
    child.stdin.on('error', reject)
    child.once('exit', (code) => reject(new Error('helper exited: ' + code)))
    timer = setTimeout(() => reject(new Error('handoff timeout')), 8000)
  })
  async function expect(type) {
    const line = await Promise.race([lines.next(), failure])
    assert(!line.done)
    verify(JSON.parse(line.value), session, type)
  }
  try {
    child.stdin.write(frame(hello))
    await expect('ready')
    await Promise.race([persist(session), failure])
    committed = true
    child.stdin.end(frame({ version: 1, type: 'commit', sessionId: hello.sessionId }))
    await expect('active')
    return session
  } catch (error) {
    if (!committed) child.kill()
    else {
      // Never start another core because a commit response was lost.
      await control(session, 'status')
      return session
    }
    throw error
  } finally {
    clearTimeout(timer)
    input.close()
    child.stdout.destroy()
    child.unref()
  }
}

// Use only with trusted same-user applications. See README for native server PID checks.
export async function control(session, type) {
  assert(['status', 'release'].includes(type))
  assert(/^[a-zA-Z0-9._-]{1,64}$/.test(session.appId))
  const pipe = createConnection('\\\\.\\pipe\\mihomo-helper-v1-' + session.appId)
  const timer = setTimeout(() => pipe.destroy(new Error('control timeout')), 4000)
  const hmac = (text) => createHmac('sha256', session.sessionId).update(text).digest()
  // Bound every response, even when another local process pre-created this pipe.
  const chunks = pipe[Symbol.asyncIterator]()
  let buf = ''
  async function read() {
    while (!buf.includes('\n')) {
      const { value, done } = await chunks.next()
      if (done) throw new Error('no reply')
      buf += value.toString('utf8')
      assert(buf.length <= 4096)
    }
    const i = buf.indexOf('\n')
    const result = JSON.parse(buf.slice(0, i))
    buf = buf.slice(i + 1)
    return result
  }
  try {
    await once(pipe, 'connect')
    const { version, challenge } = await read()
    assert.equal(version, 1)
    assert.match(challenge, /^[a-f0-9]{32}$/)
    const nonce = randomBytes(16).toString('hex')
    const proof = hmac(`v1:req:${challenge}:${nonce}:${type}`).toString('hex')
    pipe.write(frame({ version, type, nonce, proof }))
    const response = await read()
    assert(
      timingSafeEqual(
        hmac(`v1:res:${challenge}:${nonce}:${response.data}`),
        Buffer.from(response.proof, 'hex'),
      ),
    )
    const reply = JSON.parse(response.data)
    verify(
      { ...reply, sessionId: session.sessionId },
      session,
      type === 'status' ? 'active' : 'released',
    )
    return reply
  } finally {
    clearTimeout(timer)
    pipe.destroy()
  }
}
