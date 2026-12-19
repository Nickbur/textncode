import { describe, expect, it } from 'vitest';
import { pack, run } from './pack-file-icons.mjs';

const NAMES = ['crab', 'crab_light', 'file', 'folder', 'folder-open', 'folder-src', 'folder-src-open', 'nodejs'];

const MAP = {
    iconDefinitions: Object.fromEntries(
        [...NAMES, 'rust', 'typescript'].map((name) => [name, { iconPath: `../icons/${name}.svg` }]),
    ),
    fileNames: { 'package.json': 'nodejs' },
    fileExtensions: { rs: 'crab' },
    languageIds: { rust: 'rust', typescript: 'typescript' },
    folderNames: { src: 'folder-src', lib: 'folder-src' },
    folderNamesExpanded: { src: 'folder-src-open', lib: 'folder-src-open' },
    light: { fileNames: {}, fileExtensions: { rs: 'crab_light' }, folderNames: {}, folderNamesExpanded: {} },
};

const grey = (icon) => `<${icon} fill="#90a4ae">`;

describe('pack', () => {
    it('takes the icons that are used, and fills extensions from the languages', () => {
        const packed = pack(MAP, grey);
        expect(packed.extensions).toMatchObject({ rs: 'crab', ts: 'typescript', mts: 'typescript' });
        expect(Object.keys(packed.icons)).toEqual([...NAMES, 'typescript']);
        expect(packed.icons.crab).toBe('<../icons/crab.svg fill="#90a4ae">');
        expect(packed.light.extensions).toEqual({ rs: 'crab_light' });
    });

    it('makes the plain folders yellow, and only them', () => {
        const { icons } = pack(MAP, grey);
        const yellow = Object.keys(icons).filter((name) => icons[name].includes('fill="#ffca28"'));
        expect(yellow).toEqual(['folder', 'folder-open']);
        expect(() => pack(MAP, () => '<svg/>')).toThrow('the icon folder is not #90a4ae any more');
    });

    it('stops when an open folder has an icon of another name', () => {
        const other = { ...MAP, folderNamesExpanded: { src: 'folder-src-open', lib: 'folder-other' } };
        expect(() => pack(other, () => '')).toThrow('the open folder lib is not folder-src-open');
    });
});

describe('the command', () => {
    it('writes the icons and their licence', () => {
        const written = {};
        const count = run(['theme'], {
            read: (file) => (file.endsWith('.json') ? JSON.stringify(MAP) : `${grey(file)}\n`),
            write: (file, text) => (written[file] = text),
        });
        expect(count).toBeGreaterThan(5);
        expect(JSON.parse(written['assets/file-icons.json']).files).toEqual(MAP.fileNames);
        expect(written['assets/file-icons.LICENSE']).toContain('LICENSE');
        expect(() => run([])).toThrow('usage');
    });
});
