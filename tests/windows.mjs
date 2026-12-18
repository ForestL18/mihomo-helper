import { strict as assert } from 'node:assert'
import { spawn, spawnSync, execFileSync } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, readFileSync, rmSync } from 'node:fs'
import { setTimeout as delay } from 'node:timers/promises'
import { createInterface } from 'node:readline'
import { resolve } from 'node:path'
import { prepare, handoff, control } from '../examples/client.mjs'

const helper = resolve('fixture/files/mihomo-helper.exe')
const run = (...args) => execFileSync(helper, args, { timeout: 7000, encoding: 'utf8' }).trim()
const id = 'smoke-' + process.pid
const tray = {
  tooltip: 'Test client',
  menu: [{ id: 'show', label: '显示', args: [] }],
  doubleClick: 'show',
}
const start = () => spawn(resolve('fixture/engine/mihomo.exe'), ['-e', 'setInterval(()=>{},60000)'])
const core = start()
const pid = String(core.pid)
const exit = (child) => (child.exitCode === null ? once(child, 'exit') : [child.exitCode])
const send = (child, obj) => child.stdin.write(JSON.stringify(obj) + '\n')
function openMenu(session) {
  execFileSync('powershell.exe', [
    '-NoProfile', '-NonInteractive', '-Command', readFileSync('tests/open-menu.ps1', 'utf8'),
  ], {
    env: { ...process.env, TEST_HELPER_PID: String(session.helperPid) },
    windowsHide: true,
    timeout: 10000,
  })
}
const timeout = setTimeout(() => {
  core.kill()
  process.exit(1)
}, 65000)
let child
async function test() {
  assert.equal(run('--version'), 'mihomo-helper 0.2.4')
  const hello = prepare(helper, core.pid, id, tray)
  const stamp = run('inspect', pid)
  assert.equal(stamp, hello.core.stamp)
  for (const args of [
    ['identify', pid],
    ['stop', pid, stamp],
    ['tray', pid, stamp, 'unused', 'en'],
    ['trim'],
  ]) {
    const result = spawnSync(helper, args, { timeout: 3000, encoding: 'utf8' })
    assert.equal(result.status, 2)
    assert.equal(result.stdout, '')
  }
  assert.equal(run('inspect', pid), stamp)
  console.log('all four retired commands rejected without affecting the core')
  assert.equal(spawnSync(helper, ['inspect', '0']).status, 2)
  assert.equal(spawnSync(helper, ['stop-core', pid, '']).status, 4)
  assert.equal(spawnSync(helper, ['stop-core', pid, '0000000000000000']).status, 4)
  assert.equal(spawnSync(helper, ['inspect', String(process.pid)]).status, 4)
  // A matching filename outside the host installation must not confer authority.
  const foreign = spawn(resolve('other-client/mihomo.exe'), ['-e', 'setInterval(()=>{},60000)'])
  try {
    assert.equal(spawnSync(helper, ['inspect', String(foreign.pid)]).status, 4)
  } finally {
    foreign.kill()
  }
  const second = start()
  try {
    const secondPid = String(second.pid)
    const secondStamp = run('inspect', secondPid)
    const gone = exit(second)
    run('stop-core', secondPid, secondStamp)
    await gone
    assert.equal(spawnSync(helper, ['inspect', secondPid]).status, 7)
    assert.equal(spawnSync(helper, ['stop-core', secondPid, secondStamp]).status, 7)
    assert.equal(run('inspect', pid), stamp)
  } finally {
    second.kill()
  }
  const invalid = spawnSync(helper, ['serve'], {
    input: JSON.stringify({ ...hello, tray: { ...tray, program: 'other.exe' } }) + '\n',
    timeout: 7000,
  })
  assert.equal(invalid.status, 6)
  console.log('generic identity, stop, install boundary and menu validation passed')
  // A nonexistent icon must never be loaded in hidden mode, even with Explorer.
  const hidden = await handoff(
    helper,
    prepare(helper, core.pid, id + '-hidden', { ...tray, hidden: true, icon: 'missing.ico' }),
    async (pending) => {
      await assert.rejects(control(pending, 'release'), /pending/)
    },
  )
  await control(hidden, 'status')
  await control(hidden, 'release')
  assert.equal(run('inspect', pid), stamp)
  console.log('hidden handoff and release preserved the original core')
  // Exercise the same launch path used by a tray click after the host closes its pipes.
  const marker = resolve('fixture', id + '-relaunch.txt')
  const disposable = start()
  try {
    const probe = {
      ...tray,
      hidden: true,
      onCoreExit: 'show',
      menu: [{ id: 'show', label: 'Open', args: [resolve('tests/relaunch.mjs'), marker] }],
    }
    const session = await handoff(
      helper,
      prepare(helper, disposable.pid, id + '-relaunch', probe),
      async () => {},
    )
    const gone = exit(disposable)
    run('stop-core', String(disposable.pid), session.core.stamp)
    await gone
    for (let i = 0; i < 100 && !existsSync(marker); i++) await delay(50)
    assert.equal(readFileSync(marker, 'utf8'), 'ok')
    console.log('relaunched host can write logs after the handoff pipes close')
  } finally {
    disposable.kill()
    rmSync(marker, { force: true })
  }
  if (process.argv.includes('--no-shell')) {
    const result = spawnSync(helper, ['serve'], {
      input: JSON.stringify(hello) + '\n',
      encoding: 'utf8',
      timeout: 7000,
    })
    assert.equal(result.status, 6)
    assert.match(result.stderr, /register tray icon/)
    assert.equal(result.stdout, '')
    assert.equal(run('inspect', pid), stamp)
    const gone = exit(core)
    run('stop-core', pid, stamp)
    await gone
    console.log('ARM64 tray failure rolled back, original core preserved until explicit stop')
    return
  }
  for (const mode of ['wrong-session', 'abort', 'timeout']) {
    child = spawn(helper, ['serve'], { stdio: ['pipe', 'pipe', 'inherit'] })
    const lines = createInterface({ input: child.stdout })
    send(child, hello)
    assert.equal(JSON.parse((await once(lines, 'line'))[0]).type, 'ready')
    if (mode === 'wrong-session') send(child, { version: 1, type: 'commit', sessionId: 'bad' })
    if (mode === 'abort') child.stdin.end()
    assert.equal((await exit(child))[0], 6)
    assert.equal(run('inspect', pid), stamp)
    console.log(mode + ' rolled back')
  }
  // Close the reply pipe just before COMMIT. The server must remain discoverable.
  child = spawn(helper, ['serve'], { stdio: ['pipe', 'pipe', 'inherit'] })
  const lost = prepare(helper, core.pid, id + '-lost', tray)
  const lines = createInterface({ input: child.stdout })
  send(child, lost)
  const pending = JSON.parse((await once(lines, 'line'))[0])
  assert.equal(pending.type, 'ready')
  child.stdout.destroy()
  send(child, { version: 1, type: 'commit', sessionId: lost.sessionId })
  let confirmed = false
  for (let attempt = 0; attempt < 10 && !confirmed; attempt++) {
    try {
      await control(pending, 'status')
      confirmed = true
    } catch {
      await new Promise((r) => setTimeout(r, 100))
    }
  }
  assert(confirmed)
  await control(pending, 'release')
  assert.equal((await exit(child))[0], 0)
  assert.equal(run('inspect', pid), stamp)
  console.log('lost ACTIVE recovered via status')
  // Start another host instance, then let it exit after commit.
  const session = JSON.parse(
    execFileSync(process.execPath, ['tests/host.mjs', helper], {
      input: JSON.stringify(hello),
      timeout: 12000,
      encoding: 'utf8',
    }),
  )
  await assert.rejects(handoff(helper, prepare(helper, core.pid, id, tray), async () => {}))
  await assert.rejects(control({ ...session, sessionId: 'wrong' }, 'release'))
  openMenu(session)
  await control(session, 'status')
  await control(session, 'release')
  assert.equal(run('inspect', pid), stamp)
  console.log('status and release with open menu preserved the original core')
  const next = await handoff(
    helper,
    prepare(helper, core.pid, id + '-exit', tray),
    async (pending) => {
      await assert.rejects(control(pending, 'release'), /pending/)
    },
  )
  openMenu(next)
  await control(next, 'status')
  console.log('early release refused and pipe remains responsive')
  const gone = exit(core)
  run('stop-core', pid, stamp)
  await gone
  const until = Date.now() + 5000
  while (Date.now() < until) {
    try {
      process.kill(next.helperPid, 0)
    } catch {
      break
    }
    await new Promise((r) => setTimeout(r, 50))
  }
  assert.throws(() => process.kill(next.helperPid, 0))
  console.log('core exit dismissed the menu and stopped the helper')
}
try {
  await test()
} finally {
  clearTimeout(timeout)
  child?.kill()
  core.kill()
}
