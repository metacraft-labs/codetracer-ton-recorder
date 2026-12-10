// Compile one Tolk entry file with the pinned Tolk compiler (tolk-js) and
// print, as one JSON document on stdout, everything the recorder needs:
// the code BoC, the debug marks (JSON and the assembler's position BoC), the
// symbol types and the ABI. Imports are read relative to the entry file.
//
// Usage: node tolk-compile.mjs <entry.tolk>
import { runTolkCompiler, getTolkCompilerVersion } from '@ton/tolk-js';
import fs from 'node:fs';
import path from 'node:path';

const entry = process.argv[2];
if (!entry) {
  process.stderr.write('usage: tolk-compile.mjs <entry.tolk>\n');
  process.exit(2);
}
const dir = path.dirname(path.resolve(entry));
const result = await runTolkCompiler({
  entrypointFileName: path.basename(entry),
  fsReadCallback: (p) => fs.readFileSync(path.resolve(dir, p), 'utf8'),
  withDebugMarks: true,
});
if (result.status !== 'ok') {
  process.stdout.write(JSON.stringify({ status: 'error', message: result.message }));
  process.exit(1);
}
process.stdout.write(JSON.stringify({
  status: 'ok',
  tolkVersion: await getTolkCompilerVersion(),
  codeBoc64: result.codeBoc64,
  codeHashHex: result.codeHashHex,
  debugMarksBase64: result.debugMarksBase64,
  debugMarksJson: result.debugMarksJson,
  symbolTypesJson: result.symbolTypesJson,
  abiJson: result.abiJson,
}));
