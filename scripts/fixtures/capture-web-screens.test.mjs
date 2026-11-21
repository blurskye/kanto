import assert from 'node:assert/strict';
import {captureEach} from './capture-web-screens.mjs';
const captured = [], failed = [];
await captureEach(['broken', 'next'], async name => {
  if (name === 'broken') throw Error('ready button Projects');
  captured.push(name);
}, (name, error) => failed.push(`${name}: ${error.message}`));
assert.deepEqual(captured, ['next']);
assert.deepEqual(failed, ['broken: ready button Projects']);
const seen = [];
await captureEach(['hung', 'next'], async (name, signal) => {
  if (name === 'hung') {
    signal.addEventListener('abort', () => seen.push('aborted'), {once: true});
    return new Promise(() => {});
  }
  seen.push(name);
}, (name, error) => seen.push(`${name}: ${error.name}`), 10);
assert.deepEqual(seen, ['aborted', 'hung: ScreenTimeout', 'next']);
console.log('PASS: failed and hung screens report their step without blocking the next screen.');
