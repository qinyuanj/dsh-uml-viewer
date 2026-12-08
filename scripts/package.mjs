import { readFile, writeFile, mkdir, readdir, stat } from 'node:fs/promises'
import path from 'node:path'
import { createHash } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { pathToFileURL } from 'node:url'
import { writeArchive } from './archive.mjs'
import { checkVersions, root } from './version.mjs'

const PLATFORMS = {
  'win32-x64': { os: 'win32', cpu: 'x64', binaryName: 'uml-viewer.exe' },
  'darwin-arm64': { os: 'darwin', cpu: 'arm64', binaryName: 'uml-viewer' },
}
function option(args, name) {
  const index = args.indexOf(name)
  if (index < 0 || !args[index + 1]) throw new Error(`Usage: node scripts/package.mjs --binary <absolute native binary> --out <absolute output directory>; missing ${name}`)
  return args[index + 1]
}

export async function assemblePackage({ binary, output }, runVersion = spawnSync) {
  if (!path.isAbsolute(binary) || !path.isAbsolute(output)) throw new Error('--binary and --out must be absolute paths')
  const current = `${process.platform}-${process.arch}`
  const spec = PLATFORMS[current]
  if (!spec) throw new Error(`Unsupported package platform ${current}; dsh-uml-viewer ships ${Object.keys(PLATFORMS).join(', ')}`)
  if (!(await stat(binary).catch(() => null))?.isFile()) throw new Error(`Native binary does not exist: ${binary}`)
  const version = await checkVersions()
  const identity = runVersion(binary, ['--version'], {
    encoding: 'utf8', timeout: 5000, maxBuffer: 4096, killSignal: 'SIGKILL',
    windowsHide: true, shell: false,
  })
  if (identity.error || identity.signal || identity.status !== 0) {
    throw new Error(`Binary version inspection failed: ${identity.error?.message ?? identity.signal ?? `exit ${identity.status}`}`)
  }
  const reported = typeof identity.stdout === 'string'
    ? /^uml-viewer ([^\s]+)\r?\n?$/.exec(identity.stdout)?.[1] : undefined
  if (!reported || identity.stderr !== '' || Buffer.byteLength(identity.stdout) > 4096) {
    throw new Error('Binary version inspection returned missing or malformed identity')
  }
  if (reported !== version) throw new Error(`Binary version ${reported} does not match Cargo workspace ${version}`)
  const pkg = JSON.parse(await readFile(path.join(root, 'package.json'), 'utf8'))
  const optionalDependencies = Object.fromEntries(Object.keys(PLATFORMS).map(platform => [`@dsh-uml-viewer/${platform}`, version]))
  const { scripts, devDependencies, private: developmentOnly, packageManager, ...runtime } = pkg
  const mainManifest = { ...runtime, version, optionalDependencies }
  const platformManifest = {
    name: `@dsh-uml-viewer/${current}`, version, description: `Native UML viewer for ${current}`,
    license: pkg.license, repository: pkg.repository, os: [spec.os], cpu: [spec.cpu],
    files: ['bin'], exports: { './package.json': './package.json' },
  }
  const json = value => Buffer.from(JSON.stringify(value, null, 2) + '\n')
  const mainFiles = new Map([['package.json', json(mainManifest)]])
  for (const name of ['README.md', 'icon.svg', 'cordis.patch.yml', 'dsh-plugin.json', 'docs/plugin-development.md']) mainFiles.set(name, await readFile(path.join(root, name)))
  async function include(directory) {
    for (const entry of await readdir(path.join(root, directory), { withFileTypes: true })) {
      const name = `${directory}/${entry.name}`
      if (entry.isDirectory()) await include(name)
      else if (entry.isFile() && !name.endsWith('.map')) mainFiles.set(name, await readFile(path.join(root, name)))
      else if (!entry.isFile()) throw new Error(`Package input must be a regular file: ${name}`)
    }
  }
  for (const directory of ['lib', 'fonts', 'locale']) await include(directory)
  for (const required of ['lib/host.js', 'lib/client.js', 'fonts/SarasaMonoSC-Regular.ttf', 'fonts/LICENSE-Sarasa.txt']) {
    if (!mainFiles.has(required)) throw new Error(`Missing built package input ${required}; run pnpm build first`)
  }
  const binaryFiles = new Map([['package.json', json(platformManifest)], [`bin/${spec.binaryName}`, await readFile(binary)]])

  await mkdir(output, { recursive: true })
  async function emit(name, files) {
    const bytes = writeArchive(files)
    const destination = path.join(output, name)
    await writeFile(destination, bytes)
    return { path: destination, sha256: createHash('sha256').update(bytes).digest('hex'), files: [...files.keys()].sort() }
  }
  const report = {
    version, platform: current, optionalDependencies,
    main: await emit(`dsh-uml-viewer-${version}.tgz`, mainFiles),
    binary: await emit(`dsh-uml-viewer-${current}-${version}.tgz`, binaryFiles),
  }
  await writeFile(path.join(output, 'package-report.json'), JSON.stringify(report, null, 2) + '\n')
  return report
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  const args = process.argv.slice(2)
  console.log(JSON.stringify(await assemblePackage({ binary: option(args, '--binary'), output: option(args, '--out') }), null, 2))
}
