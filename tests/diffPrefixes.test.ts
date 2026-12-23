import { describe, expect, test } from 'bun:test';
import { parseUnifiedDiff } from '../src/lib/diff';

describe('parseUnifiedDiff path prefixes', () => {
  test('strips git mnemonic prefixes (diff.mnemonicPrefix=true)', () => {
    const raw = [
      'diff --git c/src/a.ts w/src/a.ts',
      'index 1111111..2222222 100644',
      '--- c/src/a.ts',
      '+++ w/src/a.ts',
      '@@ -1,1 +1,2 @@',
      ' const a = 1;',
      '+const b = 2;',
      ''
    ].join('\n');
    const [file] = parseUnifiedDiff(raw, [{ path: 'src/a.ts', status: 'M', additions: 1, deletions: 0 }]);
    expect(file.newPath).toBe('src/a.ts');
    expect(file.oldPath).toBe('src/a.ts');
    expect(file.hunks).toHaveLength(1);
  });

  test('still strips default a/ b/ prefixes', () => {
    const raw = ['diff --git a/x.ts b/x.ts', '--- a/x.ts', '+++ b/x.ts', '@@ -1 +1 @@', '-x', '+y', ''].join('\n');
    const [file] = parseUnifiedDiff(raw);
    expect(file.newPath).toBe('x.ts');
    expect(file.additions).toBe(1);
    expect(file.deletions).toBe(1);
  });
});

describe('parseUnifiedDiff stable IDs and truncation handling', () => {
  test('uses stable path-based IDs independent of file index and disambiguates duplicates', () => {
    const diffB = ['diff --git a/src/b.ts b/src/b.ts', '--- a/src/b.ts', '+++ b/src/b.ts', '@@ -1 +1 @@', '-1', '+2', ''].join('\n');
    const diffA = ['diff --git a/src/a.ts b/src/a.ts', '--- a/src/a.ts', '+++ b/src/a.ts', '@@ -1 +1 @@', '-a', '+b', ''].join('\n');

    const [onlyB] = parseUnifiedDiff(diffB);
    const [firstA, secondB] = parseUnifiedDiff(`${diffA}\n${diffB}`);

    expect(secondB.id).toBe(onlyB.id);
    expect(firstA.id).not.toBe(secondB.id);

    // Distinct paths whose sanitized slugs match still hash to distinct IDs
    const [slashFile, dashFile] = parseUnifiedDiff(
      [
        'diff --git a/foo/bar.ts b/foo/bar.ts',
        '--- a/foo/bar.ts',
        '+++ b/foo/bar.ts',
        '@@ -1 +1 @@',
        '-a',
        '+b',
        'diff --git a/foo-bar.ts b/foo-bar.ts',
        '--- a/foo-bar.ts',
        '+++ b/foo-bar.ts',
        '@@ -1 +1 @@',
        '-c',
        '+d',
        ''
      ].join('\n')
    );
    expect(slashFile.id).not.toBe(dashFile.id);

    // Duplicate paths in one diff receive deterministic disambiguator suffix
    const [dup1, dup2] = parseUnifiedDiff(`${diffA}\n${diffA}`);
    expect(dup2.id).toBe(`${dup1.id}-2`);
  });

  test('marks missing files in truncated diffs with truncated: true and clear notice', () => {
    const raw = [
      'diff --git a/src/first.ts b/src/first.ts',
      '--- a/src/first.ts',
      '+++ b/src/first.ts',
      '@@ -1 +1 @@',
      '-old',
      '+new',
      '... [diff truncated at 200 KB]'
    ].join('\n');

    const parsed = parseUnifiedDiff(raw, [
      { path: 'src/first.ts', status: 'M', additions: 1, deletions: 1 },
      { path: 'src/omitted.ts', status: 'M', additions: 42, deletions: 3 },
      { path: 'src/new-untracked.ts', status: '??', additions: 10, deletions: 0 }
    ]);

    const omitted = parsed.find((f) => f.newPath === 'src/omitted.ts');
    const untracked = parsed.find((f) => f.newPath === 'src/new-untracked.ts');

    expect(omitted?.truncated).toBe(true);
    expect(omitted?.notice).toBe('Diff truncated (exceeded 200 KB limit)');

    expect(untracked?.truncated).toBeUndefined();
    expect(untracked?.notice).toBe('Untracked file (not yet staged)');

    // Also works via explicit options.truncated or per-file meta.truncated
    const viaOption = parseUnifiedDiff(
      '',
      [{ path: 'src/big.ts', status: 'M', additions: 500, deletions: 0 }],
      { truncated: true }
    );
    expect(viaOption[0].truncated).toBe(true);
    expect(viaOption[0].notice).toBe('Diff truncated (exceeded 200 KB limit)');

    const viaMeta = parseUnifiedDiff('', [
      { path: 'src/meta-big.ts', status: 'M', additions: 500, deletions: 0, truncated: true }
    ]);
    expect(viaMeta[0].truncated).toBe(true);
    expect(viaMeta[0].notice).toBe('Diff truncated (exceeded 200 KB limit)');

    const notTruncated = parseUnifiedDiff('', [
      { path: 'src/empty.ts', status: 'M', additions: 0, deletions: 0 }
    ]);
    expect(notTruncated[0].truncated).toBeUndefined();
    expect(notTruncated[0].notice).toBe('No text diff available');
  });
});
