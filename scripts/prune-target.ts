// Deletes what the last `test.bat prune` run did not use from Cargo's target folder.
//
//   bun scripts/prune-target.ts record <command...>  runs a command that builds with Cargo
//                                                     and notes every unit Cargo used
//   bun scripts/prune-target.ts prune [--dry-run]    deletes the other units
//   bun scripts/prune-target.ts reset                forgets the notes
//
// "Used" includes units Cargo found up to date: it logs a "fingerprint at:" line for those
// too. Only profile folders with such a line are touched (a `quick` run leaves
// target\release alone), and files at the top of a profile folder (the app) are never
// deleted. Handles both of Cargo's layouts (the new one is the only one from 1.100).
//
// Only Cargo's stderr is read. A recorded command must not start Cargo through
// `bun run --filter`, which re-prints a script's stderr on stdout.
import {
  appendFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
} from 'node:fs'
import { dirname, join, resolve, sep } from 'node:path'

const root = resolve(import.meta.dir, '..')
const target = resolve(root, process.env.CARGO_TARGET_DIR || 'target')
const notes = join(target, 'used-units.txt')
// Incremental folders can't be matched to units, so they go by age.
const incrementalDays = 7

const [mode, ...args] = process.argv.slice(2)
if (mode === 'record' && args.length) process.exit(await record(args))
else if (mode === 'prune') prune(args.includes('--dry-run'))
else if (mode === 'reset') rmSync(notes, { force: true })
else {
  console.error('usage: prune-target.ts record <command...> | prune [--dry-run] | reset')
  process.exit(2)
}

async function record(command: string[]) {
  mkdirSync(target, { recursive: true })
  const env: Record<string, string | undefined> = {
    ...process.env,
    // The second name is the log target before Cargo 1.100.
    CARGO_LOG: 'cargo::compiler::fingerprint=debug,cargo::core::compiler::fingerprint=debug',
  }
  // stderr is piped to filter out the log, so ask for what a terminal would have shown.
  if (process.stderr.isTTY) {
    env.CARGO_TERM_COLOR ??= 'always'
    env.CARGO_TERM_PROGRESS_WHEN ??= 'always'
    env.CARGO_TERM_PROGRESS_WIDTH ??= String(process.stderr.columns || 80)
  }
  const child = Bun.spawn(command, { env, stdin: 'inherit', stdout: 'inherit', stderr: 'pipe' })

  const decoder = new TextDecoder()
  let pending = ''
  // A message's error chain follows on lines of its own, without the level and target.
  let inLog = false
  const handle = (segment: string) => {
    // A piped Cargo clears its progress line with 60 spaces, short of the width set above.
    // Clear the whole line instead, before the log filter can take the blank for its own.
    if (/^ +\r$/.test(segment)) {
      process.stderr.write('\x1b[K')
      return
    }
    const text = segment.replace(/\x1b\[[0-9;]*[mK]/g, '')
    if (!/\b(DEBUG|TRACE|INFO)\b.*cargo::(core::)?compiler::fingerprint/.test(text)) {
      // Cargo's own indented lines start with a verb that ends in column 12.
      const status = /^(?=.{12} ) *[A-Z]/.test(text)
      // Blank, "Caused by:" or an indented cause.
      inLog &&= !status && /^(\s*$|Caused by:|\s)/.test(text)
      if (!inLog) process.stderr.write(segment)
      return
    }
    inLog = true
    const unit = /fingerprint at: (.+?)\s*$/.exec(text)
    if (unit) appendFileSync(notes, `${unit[1]}\n`)
  }
  for await (const chunk of child.stderr) {
    pending += decoder.decode(chunk, { stream: true })
    // Cargo's progress line ends in \r, not \n.
    const segments = pending.split(/(?<=[\r\n])/)
    pending = /[\r\n]$/.test(pending) ? '' : segments.pop()!
    segments.forEach(handle)
  }
  if (pending) handle(pending)
  return await child.exited
}

type Used = { legacy: Set<string>; current: Set<string> }

// The profile folders that were built in, each with the units used there.
function usedUnits() {
  const profiles = new Map<string, Used>()
  const lines = existsSync(notes) ? readFileSync(notes, 'utf8').split('\n') : []
  for (const line of lines) {
    const path = line.trim().replaceAll('\\', '/')
    // <profile>/.fingerprint/<package>-<hash>/<file>
    const legacy = /^(.*)\/\.fingerprint\/([^/]+-[0-9a-f]{16})\/[^/]+$/.exec(path)
    // <profile>/build/<package>/<hash>/fingerprint/<file>
    const current = /^(.*)\/build\/([^/]+\/[0-9a-f]{16})\/fingerprint\/[^/]+$/.exec(path)
    const found = legacy ?? current
    if (!found) continue
    const profile = resolve(found[1])
    // Never delete outside this checkout's target folder.
    if (!profile.toLowerCase().startsWith(target.toLowerCase() + sep)) continue
    const used = profiles.get(profile) ?? { legacy: new Set(), current: new Set() }
    ;(legacy ? used.legacy : used.current).add(found[2])
    profiles.set(profile, used)
  }
  return profiles
}

function list(folder: string) {
  return existsSync(folder) ? readdirSync(folder, { withFileTypes: true }) : []
}

function size(path: string): number {
  const stat = lstatSync(path)
  if (!stat.isDirectory()) return stat.size
  return readdirSync(path).reduce((sum, name) => sum + size(join(path, name)), 0)
}

function unused(profile: string, used: Used) {
  const paths: string[] = []
  const hashed = /-[0-9a-f]{16}$/
  const hashes = new Set([...used.legacy].map((unit) => unit.slice(-16)))

  for (const folder of ['.fingerprint', 'build']) {
    for (const entry of list(join(profile, folder))) {
      if (!entry.isDirectory()) continue
      const path = join(profile, folder, entry.name)
      if (hashed.test(entry.name)) {
        if (!used.legacy.has(entry.name)) paths.push(path)
      } else if (folder === 'build') {
        for (const unit of list(path)) {
          if (!used.current.has(`${entry.name}/${unit.name}`)) paths.push(join(path, unit.name))
        }
      }
    }
  }
  for (const entry of list(join(profile, 'deps'))) {
    const hash = /-([0-9a-f]{16})(\.|$)/.exec(entry.name)?.[1]
    // With no old-layout unit in use, all of deps is left over from an older Cargo. DLLs
    // stay: a build script may have copied one there, and it would not run again.
    const stale = used.legacy.size ? hash && !hashes.has(hash) : !/\.dll$/i.test(entry.name)
    if (stale) {
      paths.push(join(profile, 'deps', entry.name))
    }
  }
  const oldest = Date.now() - incrementalDays * 24 * 60 * 60 * 1000
  for (const entry of list(join(profile, 'incremental'))) {
    const path = join(profile, 'incremental', entry.name)
    if (lstatSync(path).mtimeMs < oldest) paths.push(path)
  }
  return paths
}

function prune(dryRun: boolean) {
  const profiles = usedUnits()
  if (!profiles.size) {
    console.log('prune: no record of a build, nothing removed. Run: test.bat prune')
    return
  }
  let total = 0
  let failed = 0
  for (const [profile, used] of profiles) {
    let freed = 0
    for (const path of unused(profile, used)) {
      try {
        const bytes = size(path)
        if (!dryRun) {
          rmSync(path, { recursive: true, force: true })
          // Drop a package folder that lost its last unit.
          const parent = dirname(path)
          if (dirname(parent) === join(profile, 'build') && !readdirSync(parent).length) {
            rmSync(parent, { recursive: true })
          }
        }
        freed += bytes
      } catch (error) {
        failed++
        console.warn(`prune: could not remove ${path}: ${(error as Error).message}`)
      }
    }
    total += freed
    console.log(
      `prune: ${profile}: ${used.legacy.size + used.current.size} units kept, ${gib(freed)}`,
    )
  }
  console.log(`prune: ${dryRun ? 'would free' : 'freed'} ${gib(total)}`)
  if (failed) process.exit(1)
}

function gib(bytes: number) {
  return `${(bytes / 1024 ** 3).toFixed(2)} GiB`
}
