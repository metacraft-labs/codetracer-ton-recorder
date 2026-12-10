// Run one TVM get-method call on the TON node's own emulator (the C++
// transaction emulator shipped in @ton/sandbox) and print its full VM log.
// The recorder's differential oracle compares this log, step by step, with
// the execution it observed on tycho-vm.
//
// Reads one JSON request on stdin:
//   { codeBoc64, dataBoc64, methodId, stack: [item, ...], gasLimit,
//     unixTime, balance, addressHex, globalVersion, verbosity? }
// where an item is { type: "int", value: "<int>" } or
// { type: "cell" | "slice", boc64 }, bottom of the stack first, and
// verbosity is a sandbox log level (default full_location_stack_verbose).
// Writes one JSON document on stdout:
//   { success, exitCode, gasUsed, vmLog, error? }
import { Executor, defaultConfig } from '@ton/sandbox';
import { Address, Cell, Dictionary, beginCell } from '@ton/core';

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const req = JSON.parse(Buffer.concat(chunks).toString('utf8'));

// The sandbox's default network config, with the global version (config
// param 8) set to the TVM version the recorder executes under, so both VMs
// run by the same rules. The capabilities are kept.
function configAtVersion(version) {
  const params = Cell.fromBase64(defaultConfig).beginParse()
    .loadDictDirect(Dictionary.Keys.Int(32), Dictionary.Values.Cell());
  const p8 = params.get(8).beginParse();
  const tag = p8.loadUint(8);
  p8.loadUint(32);
  const capabilities = p8.loadUintBig(64);
  params.set(8, beginCell().storeUint(tag, 8).storeUint(version, 32)
    .storeUint(capabilities, 64).endCell());
  return beginCell().storeDictDirect(params).endCell().toBoc().toString('base64');
}

const executor = await Executor.create();
const res = await executor.runGetMethod({
  code: Cell.fromBase64(req.codeBoc64),
  data: Cell.fromBase64(req.dataBoc64),
  methodId: req.methodId,
  stack: req.stack.map((item) => (item.type === 'int'
    ? { type: 'int', value: BigInt(item.value) }
    : { type: item.type, cell: Cell.fromBase64(item.boc64) })),
  config: configAtVersion(req.globalVersion),
  verbosity: req.verbosity ?? 'full_location_stack_verbose',
  address: new Address(0, Buffer.from(req.addressHex, 'hex')),
  unixTime: req.unixTime,
  balance: BigInt(req.balance),
  randomSeed: Buffer.alloc(32),
  gasLimit: BigInt(req.gasLimit),
  debugEnabled: true,
});
const out = res.output;
process.stdout.write(JSON.stringify(out.success
  ? { success: true, exitCode: out.vm_exit_code, gasUsed: Number(out.gas_used), vmLog: out.vm_log }
  : { success: false, error: out.error }));
