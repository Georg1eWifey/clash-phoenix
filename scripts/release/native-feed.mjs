// Build and promote the signed update feed for native packages.
//
//   node scripts/release/native-feed.mjs build <directory> <version> [--without-macos]
//   node scripts/release/native-feed.mjs promote [tag]
//
// `build` verifies every package against CVR_UPDATE_PUBKEY and writes
// native-latest.json beside them. A release may be published before its macOS
// packages exist; every other package is always required. `promote` repeats that verification on a
// published stable release, then copies its feed to the `updater` release that
// installed applications poll. Uses only the Node.js standard library.
import { execFileSync } from 'node:child_process'
import { createHash, createPublicKey, verify } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { isDeepStrictEqual } from 'node:util'

const FEED = 'native-latest.json'
const UPDATER_TAG = 'updater'
const env = process.env

// Linux has no generic key: an AppImage must never be offered a deb or rpm.
const packages = (version) => ({
  [`Clash.Phoenix_${version}_x64-setup.exe`]: ['windows-x86_64-nsis', 'windows-x86_64'],
  [`Clash.Phoenix_${version}_arm64-setup.exe`]: ['windows-aarch64-nsis', 'windows-aarch64'],
  [`Clash.Phoenix_${version}_x64.app.tar.gz`]: ['darwin-x86_64-app', 'darwin-x86_64'],
  [`Clash.Phoenix_${version}_aarch64.app.tar.gz`]: ['darwin-aarch64-app', 'darwin-aarch64'],
  [`Clash.Phoenix_${version}_amd64.deb`]: ['linux-x86_64-deb'],
  [`Clash.Phoenix-${version}-1.x86_64.rpm`]: ['linux-x86_64-rpm'],
  [`Clash.Phoenix_${version}_arm64.deb`]: ['linux-aarch64-deb'],
  [`Clash.Phoenix-${version}-1.aarch64.rpm`]: ['linux-aarch64-rpm'],
  [`Clash.Phoenix_${version}_armhf.deb`]: ['linux-armv7-deb'],
  [`Clash.Phoenix-${version}-1.armv7hl.rpm`]: ['linux-armv7-rpm'],
})

const isMacos = (name) => name.endsWith('.app.tar.gz')

const required = (name) => {
  if (!env[name]) throw new Error(`${name} is required.`)
  return env[name]
}

// Accepts a raw minisign key or the base64-encoded .pub file.
function parsePublicKey(text) {
  const decoded = Buffer.from(text.trim(), 'base64').toString('utf8')
  const line = decoded.startsWith('untrusted comment:')
    ? decoded.trim().split(/\r?\n/)[1]?.trim()
    : text.trim()
  const bytes = Buffer.from(line ?? '', 'base64')
  if (bytes.length !== 42 || bytes.toString('latin1', 0, 2) !== 'Ed')
    throw new Error('CVR_UPDATE_PUBKEY is not a minisign public key.')
  const spki = Buffer.from('302a300506032b6570032100', 'hex')
  return {
    id: bytes.subarray(2, 10),
    key: createPublicKey({
      key: Buffer.concat([spki, bytes.subarray(10)]),
      format: 'der',
      type: 'spki',
    }),
  }
}

export function verifySignature(publicKey, signature, data) {
  const { id, key } = parsePublicKey(publicKey)
  const lines = Buffer.from(signature, 'base64').toString('utf8').split(/\r?\n/)
  const packet = Buffer.from(lines[1] ?? '', 'base64')
  const trusted = lines[2]?.match(/^trusted comment: (.*)$/)?.[1]
  if (packet.length !== 74 || trusted === undefined) return false
  const algorithm = packet.toString('latin1', 0, 2)
  if (!['Ed', 'ED'].includes(algorithm) || !packet.subarray(2, 10).equals(id))
    return false
  const message =
    algorithm === 'ED' ? createHash('blake2b512').update(data).digest() : data
  const detached = packet.subarray(10)
  return (
    verify(null, message, key, detached) &&
    verify(
      null,
      Buffer.concat([detached, Buffer.from(trusted)]),
      key,
      Buffer.from(lines[3] ?? '', 'base64'),
    )
  )
}

export function buildFeed(directory, version, macos = true) {
  if (!/^\d+\.\d+\.\d+$/.test(version))
    throw new Error(`Stable semantic version expected (X.Y.Z), got: ${version}`)
  const base = `https://github.com/${required('GITHUB_REPOSITORY')}/releases/download/v${version}`
  const publicKey = required('CVR_UPDATE_PUBKEY')
  const platforms = {}
  for (const [name, keys] of Object.entries(packages(version))) {
    if (!macos && isMacos(name)) continue
    const path = join(directory, name)
    const signature = readFileSync(`${path}.sig`, 'utf8').trim()
    if (!verifySignature(publicKey, signature, readFileSync(path)))
      throw new Error(`${name} is not signed by CVR_UPDATE_PUBKEY.`)
    const url = `${base}/${encodeURIComponent(name)}`
    for (const key of keys) platforms[key] = { signature, url }
  }
  return { version, platforms }
}

const gh = (...args) =>
  execFileSync('gh', args, {
    encoding: 'utf8',
    env: { ...env, GH_REPO: required('GITHUB_REPOSITORY') },
  })

function promote(requested) {
  parsePublicKey(required('CVR_UPDATE_PUBKEY'))
  const release = JSON.parse(
    gh(
      'release',
      'view',
      ...(requested ? [requested] : []),
      '--json',
      'tagName,isDraft,isPrerelease,assets',
    ),
  )
  const tag = release.tagName
  if (release.isDraft || release.isPrerelease || !/^v\d+\.\d+\.\d+$/.test(tag))
    throw new Error(`${tag} is not a published stable release.`)
  if (!release.assets.some(({ name }) => name === FEED))
    throw new Error(`${tag} has no ${FEED}; it was not built for native updates.`)

  const version = tag.slice(1)
  const macos = release.assets.some(({ name }) => isMacos(name))
  const directory = mkdtempSync(join(tmpdir(), 'native-feed-'))
  try {
    const names = Object.keys(packages(version))
      .filter((name) => macos || !isMacos(name))
      .flatMap((name) => [name, `${name}.sig`])
    gh(
      'release',
      'download',
      tag,
      '--dir',
      directory,
      ...[FEED, ...names].flatMap((name) => ['--pattern', name]),
    )
    const feed = join(directory, FEED)
    if (!isDeepStrictEqual(JSON.parse(readFileSync(feed, 'utf8')), buildFeed(directory, version, macos)))
      throw new Error(`${FEED} does not match the packages in ${tag}.`)

    const releases = JSON.parse(gh('release', 'list', '--limit', '1000', '--json', 'tagName'))
    if (!releases.some(({ tagName }) => tagName === UPDATER_TAG))
      gh(
        'release',
        'create',
        UPDATER_TAG,
        '--latest=false',
        '--title',
        'Update feed',
        '--notes',
        'Signed update metadata read by installed applications.',
      )
    gh('release', 'upload', UPDATER_TAG, feed, '--clobber')
    console.log(`Promoted ${tag} to the native update feed.`)
  } finally {
    rmSync(directory, { recursive: true, force: true })
  }
}

if (import.meta.main) {
  const [command, ...args] = process.argv.slice(2)
  const macos = args.at(-1) !== '--without-macos'
  if (command === 'build' && args.length === (macos ? 2 : 3)) {
    const feed = buildFeed(args[0], args[1], macos)
    writeFileSync(join(args[0], FEED), `${JSON.stringify(feed, null, 2)}\n`)
    console.log(`Verified ${Object.keys(feed.platforms).length} update targets.`)
  } else if (command === 'promote' && args.length <= 1) {
    promote(args[0])
  } else {
    throw new Error('Usage: native-feed.mjs build <directory> <version> [--without-macos] | promote [tag]')
  }
}
