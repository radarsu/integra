// What every competitor case shares: the engines themselves, set up headless the way their own
// test suites do (three.js needs nothing; PlayCanvas runs an application on its null graphics
// device), the fixtures, read from the same files the Rust side reads, and a loader for the sides a
// game adds (`run.mjs --sides`).

import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import * as pc from 'playcanvas';
import * as THREE from 'three';

/** The repository root (`integra/`): fixture paths are relative to it (the engine's cases read
 *  `bench/fixtures/`, a game's its own data). */
export const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

export function fixture(path) {
    return readFileSync(join(ROOT, path));
}

export function fixtureText(path) {
    return readFileSync(join(ROOT, path), 'utf8');
}

/** A PlayCanvas application with no canvas and no GPU (P/test/framework/headless.test.mjs). */
function playcanvasApp() {
    const device = new pc.NullGraphicsDevice();
    const app = new pc.AppBase(device.canvas);
    const options = new pc.AppOptions();
    options.graphicsDevice = device;
    options.componentSystems = [
        pc.RenderComponentSystem,
        pc.AnimComponentSystem,
        pc.ElementComponentSystem,
        pc.ScreenComponentSystem,
        pc.LayoutGroupComponentSystem,
        pc.LayoutChildComponentSystem,
    ];
    options.resourceHandlers = [pc.ContainerHandler, pc.TextureHandler, pc.AnimClipHandler];
    app.init(options);
    app.start();
    return { app, device };
}

/**
 * A module loaded as if imported here: bare names from the bench's node_modules, relative ones from
 * this folder. How a game's sides, which live with the game, reach three's addons and the bench's cases.
 */
const load = (specifier) => import(specifier);

export const context = { THREE, pc, load, ...playcanvasApp() };
