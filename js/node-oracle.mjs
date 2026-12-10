// Run one TVM get-method call on the TON node's own emulator (the C++
// transaction emulator shipped in @ton/sandbox) and print its full VM log.
// The recorder's differential oracle compares this log, step by step, with
// the execution it observed on tycho-vm.
//
// Reads one JSON request on stdin:
//   { codeBoc64, dataBoc64, methodId, args: ["<int>", ...], gasLimit,
//     unixTime, balance, addressHex }
// Writes one JSON document on stdout:
//   { success, exitCode, gasUsed, vmLog, error? }
import { Executor, defaultConfig } from '@ton/sandbox';
import { Address, Cell } from '@ton/core';

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const req = JSON.parse(Buffer.concat(chunks).toString('utf8'));

const executor = await Executor.create();
const res = await executor.runGetMethod({
  code: Cell.fromBase64(req.codeBoc64),
  data: Cell.fromBase64(req.dataBoc64),
  methodId: req.methodId,
  stack: req.args.map((v) => ({ type: 'int', value: BigInt(v) })),
  config: defaultConfig,
  verbosity: 'full_location_stack_verbose',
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
