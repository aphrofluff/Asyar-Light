#!/usr/bin/env node
/**
 * Local CI matrix for Asyar Light. The same script runs in GitHub Actions.
 *
 *   node scripts/check-ci.mjs          full matrix
 *   node scripts/check-ci.mjs --rust   Rust checks only
 *   node scripts/check-ci.mjs --docs   Prettier check only
 *
 * Exits non-zero on the first failing step.
 */
import { execSync } from 'node:child_process';
import { resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const launcher = resolve(root, 'asyar-launcher');

const args = new Set(process.argv.slice(2));
if (args.has('-h') || args.has('--help')) {
  console.log('Usage: node scripts/check-ci.mjs [--rust | --docs]');
  process.exit(0);
}
const onlyRust = args.has('--rust') || args.has('-r');
const onlyDocs = args.has('--docs') || args.has('-d');

function step(name, cmd, cwd = root, env = {}) {
  console.log(`\n▶ ${name}`);
  const started = Date.now();
  try {
    execSync(cmd, { cwd, stdio: 'inherit', env: { ...process.env, ...env } });
  } catch {
    console.error(`\n✗ ${name} failed (${((Date.now() - started) / 1000).toFixed(1)}s)`);
    process.exit(1);
  }
  console.log(`✓ ${name} passed (${((Date.now() - started) / 1000).toFixed(1)}s)`);
}

if (!onlyRust) {
  step('Prettier (docs, config, workflows)', 'pnpm exec prettier --check .');
}
if (!onlyDocs) {
  step('rustfmt', 'cargo fmt --all --check', launcher);
  step('clippy (-D warnings)', 'cargo clippy --workspace --all-targets -- -D warnings', launcher);
  step(
    'rustdoc (-D warnings)',
    'cargo doc --workspace --no-deps --document-private-items',
    launcher,
    {
      RUSTDOCFLAGS: '-D warnings',
    },
  );
  step('tests', 'cargo test --workspace', launcher);
}
console.log('\nAll checks passed.');
