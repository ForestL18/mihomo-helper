import { readFileSync } from 'node:fs'
import { handoff } from '../examples/client.mjs'
console.log(
  JSON.stringify(
    await handoff(process.argv[2], JSON.parse(readFileSync(0, 'utf8')), async () => {}),
  ),
)
