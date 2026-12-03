import { build, context } from 'esbuild'

const watch = process.argv.includes('--watch')

const hostOptions = {
  entryPoints: ['packages/host/src/index.ts'],
  outfile: 'lib/host.js',
  bundle: true,
  format: 'esm',
  platform: 'node',
  target: 'node22',
  external: ['@deepseek-ai/*'],
  loader: { '.md': 'text' },
  sourcemap: true,
}

const clientOptions = {
  entryPoints: ['packages/client/src/index.ts'],
  outfile: 'lib/client.js',
  bundle: true,
  format: 'cjs',
  platform: 'browser',
  target: 'es2022',
  minify: !watch,
  external: ['react', 'react/jsx-runtime'],
  define: { 'process.env.NODE_ENV': '"production"' },
  banner: {
    js: 'window.__ModuleLoader__.load({ id: "dsh-uml-viewer", factory: (require) => {'
      + 'var module = { exports: {} }; var exports = module.exports;',
  },
  footer: { js: 'return module.exports; } });' },
}

if (watch) {
  const logRebuild = (label) => ({
    name: `log-${label}`,
    setup(pluginBuild) {
      let started = 0
      pluginBuild.onStart(() => { started = Date.now() })
      pluginBuild.onEnd((result) => {
        const ms = Date.now() - started
        const status = result.errors.length ? `FAILED (${result.errors.length} errors)` : 'OK'
        console.log(`[watch] ${label} ${status} in ${ms}ms`)
      })
    },
  })
  const [hostCtx, clientCtx] = await Promise.all([
    context({ ...hostOptions, plugins: [logRebuild('lib/host.js')] }),
    context({ ...clientOptions, plugins: [logRebuild('lib/client.js')] }),
  ])
  await Promise.all([hostCtx.watch(), clientCtx.watch()])
  console.log('[watch] Watching packages/host & packages/client (Ctrl+C to stop)...')
} else {
  await Promise.all([build(hostOptions), build(clientOptions)])
}
