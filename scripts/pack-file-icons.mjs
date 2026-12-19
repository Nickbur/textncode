// Packs the icons of Material Icon Theme into assets/file-icons.json, which the app carries inside.
// Usage: node scripts/pack-file-icons.mjs <folder of the unpacked npm package material-icon-theme>
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

// VS Code asks the theme by language where it has no extension of its own.
const LANGUAGES = {
    c: ['c', 'h'],
    cpp: ['cpp', 'cc', 'cxx', 'hpp', 'hh', 'hxx'],
    csharp: ['cs'],
    css: ['css'],
    dart: ['dart'],
    go: ['go'],
    html: ['html', 'htm'],
    ini: ['ini', 'cfg', 'conf'],
    java: ['java'],
    javascript: ['js', 'mjs', 'cjs'],
    json: ['json', 'jsonc'],
    log: ['log'],
    markdown: ['md', 'markdown'],
    php: ['php'],
    python: ['py'],
    ruby: ['rb'],
    rust: ['rs'],
    shellscript: ['sh', 'bash', 'zsh'],
    sql: ['sql'],
    typescript: ['ts', 'mts', 'cts'],
    typescriptreact: ['tsx'],
    vue: ['vue'],
    xml: ['xml'],
    yaml: ['yml', 'yaml'],
};

// The folders with no icon of their own are grey in the theme. Here they have the yellow of its database folder.
const PLAIN_FOLDERS = ['folder', 'folder-open'];
const GREY = '#90a4ae';
const YELLOW = '#ffca28';

function drawing(name, svg) {
    if (!PLAIN_FOLDERS.includes(name)) {
        return svg;
    }
    if (!svg.includes(GREY)) {
        throw new Error(`the icon ${name} is not ${GREY} any more`);
    }
    return svg.replaceAll(GREY, YELLOW);
}

export function pack(map, readIcon) {
    const extensions = { ...map.fileExtensions };
    for (const [language, names] of Object.entries(LANGUAGES)) {
        const icon = map.languageIds[language];
        for (const name of icon ? names : []) {
            extensions[name] ??= icon;
        }
    }
    const { light } = map;
    const packed = {
        files: map.fileNames,
        extensions,
        folders: map.folderNames,
        open: { folder: 'folder-open' },
        light: { files: light.fileNames, extensions: light.fileExtensions, folders: light.folderNames },
    };
    for (const { folderNames, folderNamesExpanded } of [map, light]) {
        for (const [name, icon] of Object.entries(folderNames)) {
            packed.open[icon] ??= folderNamesExpanded[name];
            if (packed.open[icon] !== folderNamesExpanded[name]) {
                throw new Error(`the open folder ${name} is not ${packed.open[icon]}`);
            }
        }
    }
    const used = new Set(['file', ...Object.keys(packed.open), ...Object.values(packed.open)]);
    for (const { files, extensions: known } of [packed, packed.light]) {
        for (const icon of [...Object.values(files), ...Object.values(known)]) {
            used.add(icon);
        }
    }
    const at = (name) => map.iconDefinitions[name].iconPath;
    const icons = Object.fromEntries([...used].sort().map((name) => [name, drawing(name, readIcon(at(name)))]));
    return { icons, ...packed };
}

export function run(args, { read = readFileSync, write = writeFileSync } = {}) {
    const [folder] = args;
    if (!folder) {
        throw new Error('usage: node scripts/pack-file-icons.mjs <unpacked material-icon-theme>');
    }
    const map = JSON.parse(read(path.join(folder, 'dist', 'material-icons.json'), 'utf8'));
    const packed = pack(map, (icon) => read(path.join(folder, 'dist', icon), 'utf8').trim());
    write('assets/file-icons.json', `${JSON.stringify(packed)}\n`);
    write('assets/file-icons.LICENSE', read(path.join(folder, 'LICENSE'), 'utf8'));
    return Object.keys(packed.icons).length;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
    process.stdout.write(`ok: ${run(process.argv.slice(2))} icons\n`);
}
