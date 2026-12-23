import { describe, expect, test } from 'bun:test';
import {
  buildManualRunCommand,
  detectShellShebang,
  formatCwdShort,
  formatCwdSourceLabel,
  formatScriptExitStatus,
  hasShellScriptExtension,
  isShellScriptArtifact,
  resolveShellInterpreter,
  shellQuoteArg
} from '../src/lib/orchestratorShellScript';

describe('orchestratorShellScript helpers', () => {
  test('hasShellScriptExtension matches common shell script extensions case-insensitively', () => {
    expect(hasShellScriptExtension('set-staging-keys.sh')).toBe(true);
    expect(hasShellScriptExtension('/tmp/scripts/deploy.SH')).toBe(true);
    expect(hasShellScriptExtension('setup.bash')).toBe(true);
    expect(hasShellScriptExtension('env.zsh')).toBe(true);
    expect(hasShellScriptExtension('launch.command')).toBe(true);
    expect(hasShellScriptExtension('README.md')).toBe(false);
    expect(hasShellScriptExtension('index.ts')).toBe(false);
    expect(hasShellScriptExtension(null)).toBe(false);
  });

  test('detectShellShebang parses direct and env shebangs while rejecting non-shells', () => {
    expect(detectShellShebang('#!/usr/bin/env bash\nset -e')).toBe('bash');
    expect(detectShellShebang('#!/bin/sh\necho hi')).toBe('sh');
    expect(detectShellShebang('#!/bin/zsh -e\necho hi')).toBe('zsh');
    expect(detectShellShebang('\uFEFF#!/usr/bin/env -S bash -euo pipefail\necho ok')).toBe('bash');
    expect(detectShellShebang('#!/usr/bin/env python3\nprint(1)')).toBeNull();
    expect(detectShellShebang('#!/usr/bin/env node\nconsole.log(1)')).toBeNull();
    expect(detectShellShebang('# Markdown heading\nBody')).toBeNull();
  });

  test('isShellScriptArtifact detects .sh extensions and shebangs only on doc/spec kinds', () => {
    expect(
      isShellScriptArtifact({
        kind: 'doc',
        title: 'set-staging-keys.sh',
        path: '/Users/dev/.gemini/brain/123/scratch/set-staging-keys.sh',
        content: null
      })
    ).toBe(true);

    expect(
      isShellScriptArtifact({
        kind: 'doc',
        title: 'Rotate keys helper',
        path: null,
        content: '#!/usr/bin/env bash\nread -r -s -p "Key: " K\n'
      })
    ).toBe(true);

    // Loaded content fallback detects shebang even when artifact.content was null
    expect(
      isShellScriptArtifact(
        { kind: 'spec', title: 'Helper', path: 'scripts/helper', content: null },
        '#!/bin/zsh\necho ok\n'
      )
    ).toBe(true);

    // Non-script markdown doc returns false
    expect(
      isShellScriptArtifact({
        kind: 'spec',
        title: 'Spec: Auth Flow',
        path: 'docs/spec.md',
        content: '# Spec\nDetails'
      })
    ).toBe(false);

    // Non-doc/spec kinds are never treated as runnable shell scripts
    expect(
      isShellScriptArtifact({
        kind: 'mockup',
        title: 'preview.sh',
        path: 'preview.sh',
        content: '#!/bin/bash\n'
      })
    ).toBe(false);
  });

  test('resolveShellInterpreter picks shebang, then .zsh extension, defaulting to bash', () => {
    expect(resolveShellInterpreter('#!/bin/zsh\necho 1', 'run.sh')).toBe('zsh');
    expect(resolveShellInterpreter('echo 1', 'setup.zsh')).toBe('zsh');
    expect(resolveShellInterpreter('echo 1', 'setup.sh')).toBe('bash');
  });

  test('shellQuoteArg and buildManualRunCommand safely quote paths with spaces and quotes', () => {
    expect(shellQuoteArg('/tmp/simple-script.sh')).toBe('/tmp/simple-script.sh');
    expect(shellQuoteArg("/tmp/my 'weird' script.sh")).toBe("'/tmp/my '\\''weird'\\'' script.sh'");
    expect(buildManualRunCommand('/tmp/a b.sh', 'bash')).toBe("bash '/tmp/a b.sh'");
    expect(buildManualRunCommand('/tmp/a.sh', 'evil;rm')).toBe('bash /tmp/a.sh');
    expect(buildManualRunCommand(null, 'bash')).toBeNull();
  });

  test('formatCwdShort and formatCwdSourceLabel format working directory labels cleanly', () => {
    expect(formatCwdShort('/Users/alice')).toBe('~');
    expect(formatCwdShort('/Users/alice/code/monorepo')).toBe('~/code/monorepo');
    expect(formatCwdShort('/Users/alice/a/b/c/monorepo')).toBe('~/…/c/monorepo');
    expect(formatCwdShort('/var/tmp/a/b/c')).toBe('…/b/c');
    expect(formatCwdSourceLabel('helium')).toBe('Selected by Helium');
    expect(formatCwdSourceLabel('workspace')).toBe('Task workspace');
  });

  test('formatScriptExitStatus distinguishes running, clean exit 0, and non-zero exits', () => {
    expect(formatScriptExitStatus('running', null)).toEqual({ tone: 'running', label: 'Running' });
    expect(formatScriptExitStatus('exited', 0)).toEqual({ tone: 'success', label: '✓ Exited 0' });
    expect(formatScriptExitStatus('exited', 1)).toEqual({ tone: 'error', label: '✗ Exited 1' });
    expect(formatScriptExitStatus('exited', 130)).toEqual({ tone: 'error', label: '✗ Exited 130' });
  });
});
