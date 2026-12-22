import { describe, expect, it } from 'vitest';
import { GROUPS, check, inGroup, run, sourcePath, sum } from './coverage-check.mjs';

/** A file of an llvm-cov summary with `covered` of `count` lines and regions. */
function file(path, covered, count) {
    return {
        filename: `E:\\projects\\textncode\\src\\${path.replace(/\//g, '\\')}`,
        summary: { lines: { count, covered }, regions: { count, covered } },
    };
}

/** A summary that passes: every logic group at 90% or more, all files at 85%. */
function report(extra = []) {
    return {
        data: [
            {
                files: [
                    file('git/graph.rs', 95, 100),
                    file('text/encoding.rs', 92, 100),
                    file('text/lines.rs', 98, 100),
                    file('files/disk.rs', 100, 100),
                    file('huge/rows.rs', 100, 100),
                    file('notes/place.rs', 100, 100),
                    file('main.rs', 50, 100),
                    ...extra,
                ],
            },
        ],
    };
}

describe('paths', () => {
    it('reads a file path from src on any system', () => {
        expect(sourcePath('E:\\projects\\textncode\\src\\text\\lines.rs')).toBe('text/lines.rs');
        expect(sourcePath('/Users/dev/textncode/src/main.rs')).toBe('main.rs');
        expect(sourcePath('main.rs')).toBe('main.rs');
    });

    it('tells the logic from the drawing code', () => {
        const [text, files, git, huge, notes] = GROUPS;
        expect(inGroup(text, 'text/matcher.rs')).toBe(true);
        expect(inGroup(text, 'ui/editing.rs')).toBe(false);
        expect(inGroup(files, 'files/tree.rs')).toBe(true);
        expect(inGroup(files, 'session.rs')).toBe(true);
        expect(inGroup(files, 'main.rs')).toBe(false);
        expect(inGroup(git, 'git/status.rs')).toBe(true);
        expect(inGroup(git, 'ui/history.rs')).toBe(false);
        expect(inGroup(huge, 'huge/source.rs')).toBe(true);
        expect(inGroup(huge, 'keeping.rs')).toBe(true);
        expect(inGroup(huge, 'ui/huge_view.rs')).toBe(false);
        expect(inGroup(notes, 'notes/place.rs')).toBe(true);
        expect(inGroup(notes, 'ui/note_places.rs')).toBe(true);
        expect(inGroup(notes, 'ui/notes.rs')).toBe(false);
    });

    it('leaves out what a group excepts', () => {
        const group = { name: 'some', files: [/^a\//], except: [/^a\/b\.rs$/] };
        expect(inGroup(group, 'a/c.rs')).toBe(true);
        expect(inGroup(group, 'a/b.rs')).toBe(false);
    });
});

describe('the verdict', () => {
    it('adds files up and counts an empty set as whole', () => {
        const total = sum([file('a.rs', 1, 4), file('b.rs', 3, 4)]);
        expect(total.lines).toEqual({ count: 8, covered: 4, percent: 50 });
        expect(sum([]).regions.percent).toBe(100);
    });

    it('passes with every group at 90% and the whole at 80%', () => {
        const { ok, lines } = check(report());
        expect(ok).toBe(true);
        expect(lines[0]).toBe('ok: all 7 files: lines 90.71% of 700, regions 90.71% of 700 (at least 80%)');
        expect(lines[1]).toBe('ok: text, 2 files: lines 95.00% of 200, regions 95.00% of 200 (at least 90%)');
    });

    it('fails below 80% in all, or below 90% in a group', () => {
        const low = check(report([file('logging.rs', 0, 100)]));
        expect(low.ok).toBe(false);
        expect(low.lines[0]).toMatch(/^FAIL: all 8 files: lines 79\.38% of 800/);
        const group = check(report([file('git/refs.rs', 60, 100), file('ui/shell.rs', 100, 100)]));
        expect(group.ok).toBe(false);
        expect(group.lines).toContain('FAIL: git, 2 files: lines 77.50% of 200, regions 77.50% of 200 (at least 90%)');
    });

    it('fails when a group finds no file', () => {
        const { ok, lines } = check({ data: [{ files: [file('main.rs', 100, 100)] }] });
        expect(ok).toBe(false);
        expect(lines).toContain("FAIL: git: no file matches, the group's patterns are out of date");
    });
});

describe('the command', () => {
    it('prints the verdict and returns its exit code', () => {
        const out = [];
        const write = (text) => out.push(text);
        expect(
            run(['summary.json'], { read: () => JSON.stringify(report([file('ui/app.rs', 100, 100)])), write }),
        ).toBe(0);
        expect(out.pop()).toMatch(/^ok: all 8 files/);
        expect(run(['summary.json'], { read: () => JSON.stringify(report([file('main.rs', 0, 400)])), write })).toBe(1);
        expect(run([], { write })).toBe(1);
        expect(out.pop()).toBe('FAIL coverage: usage: node scripts/coverage-check.mjs <llvm-cov summary.json>\n');
    });
});
