from pathlib import Path
import re
import tomllib
import unittest

REPO = Path(__file__).resolve().parents[1]
ALLOW = re.compile(r'allow\(\s*clippy::disallowed_methods\s*\)')
TEST_ONLY = re.compile(r'cfg_attr\(\s*test\s*,\s*allow\(\s*clippy::disallowed_methods\s*\)\s*\)')
ADAPTERS = {
    'crates/quality-core/src/process.rs': 'the quality tools\' one process boundary',
    'crates/quality-core/src/process_unix.rs': 'the Unix process-group backend for quality-core::process',
}
FIX = ('launch through crates/quality-core/src/process.rs, or add the file to ADAPTERS '
       'in scripts/test_process_boundary.py with the reason it is a boundary')

TOOLS = ('crapper', 'mutator', 'dryer')


def violations(files):
    found = []
    for path, text in files:
        if path in ADAPTERS:
            continue
        for number, line in enumerate(text.splitlines(), 1):
            if ALLOW.search(line) and not TEST_ONLY.search(line):
                found.append(f'{path}:{number}: {line.strip()}; {FIX}')
    return found


def production_sources():
    for path in sorted((REPO / 'crates').glob('*/src/**/*.rs')):
        yield path.relative_to(REPO).as_posix(), path.read_text(encoding='utf-8')


def workspace_crates():
    return {path.parent.name for path in (REPO / 'crates').glob('*/Cargo.toml')}


def internal_dependencies(name):
    manifest = tomllib.loads((REPO / 'crates' / name / 'Cargo.toml').read_text(encoding='utf-8'))
    tables = [manifest.get(table, {})
              for table in ('dependencies', 'dev-dependencies', 'build-dependencies')]
    for target in manifest.get('target', {}).values():
        tables.extend(target.get(table, {})
                      for table in ('dependencies', 'dev-dependencies', 'build-dependencies'))
    found = {dependency for table in tables for dependency in table}
    return found & workspace_crates()


class ProcessBoundary(unittest.TestCase):
    def test_production_sources_escape_the_launch_lint_only_in_the_adapters(self):
        found = violations(production_sources())
        self.assertEqual([], found, '\n' + '\n'.join(found))

    def test_every_listed_adapter_still_exists(self):
        missing = [path for path in ADAPTERS if not (REPO / path).is_file()]
        self.assertEqual([], missing)

    def test_the_companion_adapter_is_gone(self):
        self.assertFalse((REPO / 'crates/companion').exists())
        self.assertEqual([], sorted(p.name for p in (REPO / 'scripts').glob('uml_*.py')))

    def test_the_scan_spares_test_only_lifts_and_names_every_other_escape(self):
        source = ('#![cfg_attr(test, allow(clippy::disallowed_methods))]\n'
                  'fn a() {}\n'
                  '#[allow(clippy::disallowed_methods)]\n'
                  'fn b() { std::process::Command::new("x"); }\n'
                  '    #![allow( clippy::disallowed_methods )]\n')
        self.assertEqual([f'crates/frame/src/frame.rs:3: #[allow(clippy::disallowed_methods)]; {FIX}',
                          f'crates/frame/src/frame.rs:5: #![allow( clippy::disallowed_methods )]; {FIX}'],
                         violations([('crates/frame/src/frame.rs', source)]))
        self.assertEqual([], violations([('crates/quality-core/src/process.rs', source)]))

    def test_the_quality_tools_depend_on_quality_core_and_no_other_workspace_crate(self):
        found = {name: sorted(internal_dependencies(name)) for name in TOOLS}
        self.assertEqual({name: ['quality-core'] for name in TOOLS}, found,
                         'the quality tools may depend on quality-core only (ADR 0012)')


if __name__ == '__main__':
    unittest.main()
