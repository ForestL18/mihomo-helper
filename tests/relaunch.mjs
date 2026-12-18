import { renameSync, writeFileSync } from 'node:fs'

const marker = process.argv[2]
let result = 'ok'
try {
  for (const stream of [process.stdout, process.stderr]) {
    stream.on('error', () => {})
    await new Promise((resolve, reject) => {
      stream.write('resumed host log\n', (error) => (error ? reject(error) : resolve()))
    })
  }
} catch (error) {
  result = String(error)
}
writeFileSync(marker + '.tmp', result)
renameSync(marker + '.tmp', marker)
