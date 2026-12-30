// One function per vector file: it derives the file's expected values from its
// inputs, and compares them through `check(where, derived, stored)`.
//
// NOT_COMPARED lists, by file, the fields no comparison depends on, and why.
// `derive.mjs --self-test` keeps that list exact in both directions.

import {
  DOMAIN,
  MAX_EXECUTION_SPEC,
  MAX_RECEIPT_METADATA,
  PAYLOAD,
  Refused,
  State,
  TX_TYPE,
  U128_MAX,
  U64_MAX,
  ZERO32,
  accountBytes,
  ascii,
  blake3,
  blockBytes,
  blockSigningHash,
  cat,
  chainId,
  changesBytes,
  compact,
  equationHolds,
  genesisBlock,
  headerBytes,
  integer,
  isTransaction,
  parseGenesis,
  payload,
  publicKey,
  receiptSigningPayload,
  sign,
  stateRoot,
  strictRule,
  taskBytes,
  taskId,
  transactionsRoot,
  txFields,
  txSigningPayload,
  uint,
  unhex,
  vec,
} from "./rules.mjs";

// ── Reading inputs ───────────────────────────────────────────────────────

const hex = (bytes) => bytes.toString("hex");
const byte = (n) => hex(uint(n, 1));
const named = (list, name) => {
  const found = list.filter((x) => x.name === name);
  if (found.length !== 1) throw new Refused(`${found.length} entries named ${name}`);
  return found[0];
};
const member = (object, key) => {
  if (!Object.hasOwn(object, key)) throw new Refused(`unknown name ${key}`);
  return object[key];
};
/** An object without the members that hold prose. */
const without = (object, ...prose) => Object.fromEntries(Object.entries(object).filter(([k]) => !prose.includes(k)));
/** A 32-byte value, or the placeholder a file defines for one. */
const key = (value, placeholder, bytes) => (value === placeholder ? bytes : unhex(value, 32));

/** Bytes written as { pattern: "literal", hex } or { pattern: "repeat", byte, length }. */
function pattern(p) {
  if (p.pattern === "literal") return unhex(p.hex);
  if (p.pattern === "repeat") return Buffer.alloc(p.length, unhex(p.byte, 1));
  throw new Refused(`unknown pattern ${p.pattern}`);
}
const readTask = (t) => ({
  version: t.version,
  submitter: unhex(t.submitter, 32),
  executor: unhex(t.executor, 32),
  salt: unhex(t.salt, 32),
  input_commitment: unhex(t.input_commitment, 32),
  execution_spec: pattern(t.execution_spec),
});
const readReceipt = (r) => ({
  version: r.version,
  task_id: unhex(r.task_id, 32),
  input_commitment: unhex(r.input_commitment, 32),
  output_commitment: unhex(r.output_commitment, 32),
  executor: unhex(r.executor, 32),
  metadata: pattern(r.metadata),
});

/** The receipt key and its receipts, signed here, from receipt-v1. */
function receipts(context) {
  const doc = context.vectors("receipt/receipt-v1");
  const seed = unhex(doc.test_key.ed25519_seed, 32);
  const signed = (name) => {
    const body = receiptSigningPayload(readReceipt(named(doc.valid, name).receipt));
    return { body, hash: blake3(body), signature: sign(seed, blake3(body)) };
  };
  return { seed, public: publicKey(seed), signed };
}
/** The executor key of compute-task-v2, and its tasks' bytes. */
function tasks(context) {
  const doc = context.vectors("compute-task/compute-task-v2");
  const seed = unhex(doc.test_keys.executor.ed25519_seed, 32);
  const list = doc.tasks.map((t) => {
    const bytes = taskBytes(readTask(t.task));
    return { name: t.name, fields: readTask(t.task), bytes, id: taskId(bytes) };
  });
  return { executorSeed: seed, executor: publicKey(seed), list };
}
const DEV_AUTHORITY_SEED = blake3(ascii("mbongo:dev-authority:v1"));

// ── Parts several files share ────────────────────────────────────────────

const domain = (bytes) => ({ ascii: bytes.toString("ascii"), hex: bytes, length: bytes.length });
/** The dev network every v2 transaction signs for. */
function chain(check, doc, context) {
  const id = chainId(context.devGenesisFile);
  check("chain.chain_id", id, doc.chain.chain_id);
  check("chain.signing_domain", domain(DOMAIN.transaction), doc.chain.signing_domain);
  // One chain identifier stands for "another network" in every file; the
  // nonce-boundary family signs for it, which is what derives it.
  if ("other_chain_id" in doc.chain) {
    check("chain.other_chain_id", context.vectors("transaction/nonce-boundary-v2").chain.other_chain_id, doc.chain.other_chain_id);
  }
  return id;
}

/** Everything a file may state about one transaction signed with `seed`. */
function transaction(check, seed, chainIdBytes, type, receiver, amount, nonce, body) {
  const fields = txFields(type, publicKey(seed), receiver, amount, nonce, body);
  const message = txSigningPayload(chainIdBytes, fields);
  const signature = sign(seed, message);
  const full = cat(fields, signature);
  check("strict verdict", strictRule(publicKey(seed), message, signature), "valid");
  check("decodes with nothing left", isTransaction(full), true);
  return {
    tx_type_byte: fields.subarray(0, 1),
    amount_u128_le: uint(amount, 16),
    nonce_u64_le: uint(nonce, 8),
    payload_byte: body.subarray(0, 1),
    task_offset: fields.length - body.length + 1,
    receipt_offset: fields.length - body.length + 1,
    transaction_fields_length: fields.length,
    transaction_fields: fields,
    signing_payload_length: message.length,
    signing_payload: message,
    transaction_signature: signature,
    full_transaction_length: full.length,
    full_transaction: full,
    transaction_hash: blake3(full),
  };
}
/** Bytes that must not decode, and their length. */
function malformed(check, list, count, decodes) {
  check("malformed_encodings count", list.length, count);
  for (const m of list) {
    const bytes = unhex(m.hex);
    check(`malformed ${m.name} decodes`, decodes(bytes), false);
    check(`malformed ${m.name} length`, bytes.length, m.hex_length);
  }
}

const HEX32 = /^0x[0-9a-f]{64}$/;
const wire = (bytes) => `0x${hex(bytes)}`;
const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const wireHex = (value, length) => {
  if (typeof value !== "string" || !value.startsWith("0x")) throw new Refused(`no 0x: ${value}`);
  return unhex(value.slice(2), length);
};
const wireBytes = (value, length) => {
  if (!Array.isArray(value) || !value.every((b) => Number.isInteger(b) && b >= 0 && b <= 255)) throw new Refused("not a byte array");
  if (length !== undefined && value.length !== length) throw new Refused(`${value.length} bytes, not ${length}`);
  return Buffer.from(value);
};
/** The bytes of a payload in the JSON form of rpc_v0.4. */
function wirePayload(p) {
  if (p === "None") return payload.none();
  if (!isObject(p) || Object.keys(p).length !== 1) throw new Refused("not a payload");
  const [[variant, v]] = Object.entries(p);
  const members = (names) => {
    if (Object.keys(v).sort().join() !== [...names].sort().join()) throw new Refused(`members of ${variant}`);
  };
  if (variant === "ComputeTask") {
    members(["version", "submitter", "executor", "salt", "input_commitment", "execution_spec"]);
    return payload.task(
      taskBytes({
        version: v.version,
        submitter: wireHex(v.submitter, 32),
        executor: wireHex(v.executor, 32),
        salt: wireBytes(v.salt, 32),
        input_commitment: wireBytes(v.input_commitment, 32),
        execution_spec: wireBytes(v.execution_spec),
      }),
    );
  }
  if (variant === "AnchorReceipt") {
    members(["version", "task_id", "input_commitment", "output_commitment", "executor", "metadata", "signature"]);
    const body = receiptSigningPayload({
      version: v.version,
      task_id: wireBytes(v.task_id, 32),
      input_commitment: wireBytes(v.input_commitment, 32),
      output_commitment: wireBytes(v.output_commitment, 32),
      executor: wireHex(v.executor, 32),
      metadata: wireBytes(v.metadata),
    });
    return payload.receipt(cat(body, wireHex(v.signature, 64)));
  }
  throw new Refused(`unknown payload ${variant}`);
}
const wireFields = (t) =>
  txFields(t.tx_type, wireHex(t.sender, 32), wireHex(t.receiver, 32), t.amount, t.nonce, wirePayload(t.payload));
const wireTransaction = (t) => cat(wireFields(t), wireHex(t.signature, 64));

/** The block of compute-task-rpc-v3, from its JSON form. */
function wireBlock(doc) {
  const { header: h, body, producer_signature } = doc.block.object;
  const transactions = body.transactions.map(wireTransaction);
  const header = headerBytes({
    parent_hash: wireHex(h.parent_hash, 32),
    state_root: wireHex(h.state_root, 32),
    transactions_root: wireHex(h.transactions_root, 32),
    timestamp: h.timestamp,
    height: h.height,
    producer: wireHex(h.producer, 32),
  });
  const signature = wireHex(producer_signature, 64);
  return { transactions, header, signature, height: h.height, encoding: blockBytes(header, transactions, signature) };
}

// ── The families ─────────────────────────────────────────────────────────

function receiptV1(check, doc) {
  check("fixture_version", 1, doc.fixture_version);
  const seed = unhex(doc.test_key.ed25519_seed, 32);
  check("test_key", publicKey(seed), doc.test_key.public_key);
  check("metadata_max_bytes", MAX_RECEIPT_METADATA, doc.metadata_max_bytes);
  check(
    "canonical_field_order",
    ["version", "task_id", "input_commitment", "output_commitment", "executor", "metadata", "signature"],
    doc.canonical_field_order,
  );
  const derived = (receipt, signature) => {
    const body = receiptSigningPayload(receipt);
    const s = signature ?? sign(seed, blake3(body));
    return {
      metadata_compact_prefix: compact(receipt.metadata.length),
      signing_payload_length: body.length,
      signing_payload: body,
      receipt_hash: blake3(body),
      executor_signature: s,
      full_encoding_length: body.length + s.length,
      full_encoding: cat(body, s),
      rejected_by:
        receipt.metadata.length > MAX_RECEIPT_METADATA
          ? "metadata_bound"
          : strictRule(receipt.executor, blake3(body), s) !== "valid"
            ? "signature"
            : "nothing",
    };
  };
  check("valid count", doc.valid.length, 5);
  for (const v of doc.valid) {
    const d = derived(readReceipt(v.receipt));
    check(`${v.name}`, d, v.expected);
    check(`${v.name} rejected by`, d.rejected_by, "nothing");
  }
  check("invalid count", doc.invalid.length, 3);
  for (const v of doc.invalid) {
    const signature = v.receipt.signature === undefined ? undefined : unhex(v.receipt.signature, 64);
    check(`${v.name}`, derived(readReceipt(v.receipt), signature), v.expected);
  }
}

function accountV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  const width = { address: 32, balance: 16, nonce: 8 };
  check("layout.length", width.address + width.balance + width.nonce, doc.layout.length);
  check("layout.offsets", { address: 0, balance: width.address, nonce: width.address + width.balance }, doc.layout.offsets);
  check("valid count", doc.valid.length, 4);
  for (const v of doc.valid) {
    const { address, balance, nonce } = v.account;
    const encoding = accountBytes(key(address, "<test_key>", receipts(context).public), balance, nonce);
    check(
      v.name,
      { balance_u128_le: uint(balance, 16), nonce_u64_le: uint(nonce, 8), encoding_length: encoding.length, encoding },
      v.expected,
    );
  }
  malformed(check, doc.malformed_encodings, 3, (bytes) => bytes.length === 56);
}

function genesisV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  check("max_file_bytes", 2 ** 20, doc.max_file_bytes);
  check(
    "error_classes",
    ["TooLarge", "NotUtf8", "NotCanonical", "Schema", "Name", "Timestamp", "Address", "Amount", "SupplyOverflow", "AllocationOrder", "AuthorityCount", "Authority"],
    doc.error_classes,
  );
  check("valid count", doc.valid.length, 4);
  for (const v of doc.valid) {
    const file = unhex(v.file_hex);
    check(`${v.name} text`, Buffer.from(v.text, "utf8"), v.file_hex);
    check(`${v.name} chain_id`, chainId(file), v.chain_id);
    check(`${v.name} content`, parseGenesis(file), v.expected);
  }
  const dev = named(doc.valid, "dev");
  check("the committed dev genesis file", context.devGenesisFile, dev.file_hex);
  const amountOf = (seed) => named(dev.expected.allocations.map((a) => ({ ...a, name: a.address })), hex(publicKey(seed))).amount;
  const seeds = { account: unhex(doc.dev.account_seed, 32), worker: unhex(doc.dev.worker_seed, 32) };
  check(
    "dev",
    {
      account_seed: seeds.account,
      account: publicKey(seeds.account),
      amount: amountOf(seeds.account),
      worker_seed: seeds.worker,
      worker: publicKey(seeds.worker),
      worker_amount: amountOf(seeds.worker),
      authority_seed: DEV_AUTHORITY_SEED,
      authority: publicKey(DEV_AUTHORITY_SEED),
    },
    doc.dev,
  );
  check("dev authority in the file", publicKey(DEV_AUTHORITY_SEED), dev.expected.authority);
  check("invalid count", doc.invalid.length, 35);
  for (const v of doc.invalid) check(`invalid ${v.name}`, parseGenesis(unhex(v.file_hex)).error ?? "accepted", v.error);
}

function computeTaskV2(check, doc, context) {
  check("fixture_version", 2, doc.fixture_version);
  const id = chain(check, doc, context);
  const submitterSeed = receipts(context).seed;
  const executorSeed = unhex(doc.test_keys.executor.ed25519_seed, 32);
  check("submitter key", publicKey(submitterSeed), doc.test_keys.submitter.public_key);
  check("executor key", publicKey(executorSeed), doc.test_keys.executor.public_key);
  check(
    "canonical_field_order",
    ["version", "submitter", "executor", "salt", "input_commitment", "execution_spec"],
    doc.envelope.canonical_field_order,
  );
  check("envelope.version", 1, doc.envelope.version);
  check("domain_task", domain(DOMAIN.task), without(doc.domain_task, "note"));
  check("execution_spec_max_bytes", MAX_EXECUTION_SPEC, doc.execution_spec_max_bytes);
  const maximal = taskBytes({
    version: 1,
    submitter: ZERO32,
    executor: ZERO32,
    salt: ZERO32,
    input_commitment: ZERO32,
    execution_spec: Buffer.alloc(MAX_EXECUTION_SPEC),
  });
  check("maximal_sizes", { canonical_task: maximal.length, task_id_preimage: DOMAIN.task.length + maximal.length }, doc.maximal_sizes);
  check(
    "fixed_bytes_before_task",
    txFields("ComputeTask", ZERO32, ZERO32, 0, 0, payload.task(Buffer.alloc(0))).length,
    doc.signing_formula.fixed_bytes_before_task,
  );
  check(
    "discriminants",
    { "TransactionType::ComputeTask": byte(TX_TYPE.ComputeTask), "TransactionPayload::ComputeTask": byte(PAYLOAD.ComputeTask) },
    without(doc.discriminants, "note"),
  );

  const bytes = {};
  const taskCase = (v) => {
    const task = readTask(v.task);
    bytes[v.name] = taskBytes(task);
    check(
      v.name,
      {
        execution_spec_compact_prefix: compact(task.execution_spec.length),
        canonical_task_length: bytes[v.name].length,
        canonical_task: bytes[v.name],
        task_id_preimage_length: DOMAIN.task.length + bytes[v.name].length,
        task_id: taskId(bytes[v.name]),
      },
      v.expected,
    );
    return task.execution_spec.length <= MAX_EXECUTION_SPEC;
  };
  check("tasks count", doc.tasks.length, 4);
  for (const v of doc.tasks) check(`${v.name} within the bound`, taskCase(v), true);
  check("rejected count", doc.rejected.length, 1);
  for (const v of doc.rejected) {
    const valid = taskCase(v);
    check(`${v.name} consensus`, { valid, rule: valid ? null : "n" }, without(v.consensus, "reason"));
  }

  const base = named(doc.tasks, doc.identity.base_vector);
  check("identity variants count", doc.identity.variants.length, 5);
  for (const v of doc.identity.variants) {
    const changed = Object.keys(v.task).filter((f) => JSON.stringify(v.task[f]) !== JSON.stringify(base.task[f]));
    check("the one field that differs from the base", changed.join(), v.changed_field);
    check(`${v.changed_field} changes task_id`, taskId(taskBytes(readTask(v.task))), v.expected.task_id);
  }
  const wrongTags = doc.wrong_tag_diagnostics;
  const body = member(bytes, wrongTags.base_vector);
  check(
    "wrong_tag_diagnostics",
    {
      tag_scale_encoded: blake3(cat(vec(DOMAIN.task), body)),
      tag_nul_terminated: blake3(cat(DOMAIN.task, Buffer.alloc(1), body)),
      no_tag: blake3(body),
      hex_rendering_hashed: blake3(ascii(hex(cat(DOMAIN.task, body)))),
    },
    without(wrongTags, "base_vector", "note"),
  );

  check("valid count", doc.valid.length, 3);
  const full = {};
  for (const v of doc.valid) {
    const t = v.transaction;
    check(`${v.name} sender`, "<task.submitter>", t.sender);
    check(`${v.name} receiver, rule (l)`, ZERO32, t.receiver);
    const d = transaction(check, submitterSeed, id, "ComputeTask", ZERO32, t.amount, t.nonce, payload.task(member(bytes, v.task_vector)));
    full[v.name] = d.full_transaction;
    check(v.name, d, v.expected);
  }
  const s = doc.serialized_transaction;
  check("serialized_transaction", wireTransaction(s.object), hex(member(full, s.vector)));
}

function anchorBindingV2(check, doc, context) {
  check("fixture_version", 2, doc.fixture_version);
  const id = chain(check, doc, context);
  const { list, executorSeed } = tasks(context);
  const submitterSeed = receipts(context).seed;
  check("executor key", publicKey(executorSeed), doc.test_keys.executor.public_key);
  check("submitter key", publicKey(submitterSeed), doc.test_keys.submitter.public_key);
  check("vectors count", doc.vectors.length, 5);
  for (const v of doc.vectors) {
    const receipt = readReceipt(v.receipt);
    const seed = [executorSeed, submitterSeed].find((s) => publicKey(s).equals(receipt.executor));
    if (seed === undefined) throw new Refused(`${v.name}: no test key for the executor`);
    const body = receiptSigningPayload(receipt);
    const signature = sign(seed, blake3(body));
    check(`${v.name} sender`, "<receipt.executor>", v.transaction.sender);
    check(`${v.name} receiver`, ZERO32, v.transaction.receiver);
    check(
      v.name,
      {
        ...transaction(check, seed, id, "AnchorReceipt", ZERO32, v.transaction.amount, v.transaction.nonce, payload.receipt(cat(body, signature))),
        receipt_signing_payload_length: body.length,
        receipt_hash: blake3(body),
        executor_signature: signature,
        receipt_full_encoding: cat(body, signature),
      },
      v.expected,
    );
    // Rules (q), (r), (s) of RFC 0005, in that order.
    const task = list.find((t) => t.id.equals(receipt.task_id));
    const rule =
      task === undefined ? "q" : !task.fields.input_commitment.equals(receipt.input_commitment) ? "r" : !task.fields.executor.equals(receipt.executor) ? "s" : null;
    check(`${v.name} task`, task?.name ?? null, v.task_vector);
    check(`${v.name} consensus`, { valid: rule === null, rule }, without(v.consensus, "reason"));
  }
}

function anchorReceiptV2(check, doc, context) {
  check("fixture_version", 2, doc.fixture_version);
  const id = chain(check, doc, context);
  const { seed, signed } = receipts(context);
  check(
    "fixed_bytes_before_receipt",
    txFields("AnchorReceipt", ZERO32, ZERO32, 0, 0, payload.receipt(Buffer.alloc(0))).length,
    doc.signing_formula.fixed_bytes_before_receipt,
  );
  check(
    "discriminants",
    { "TransactionType::AnchorReceipt": byte(TX_TYPE.AnchorReceipt), "TransactionPayload::AnchorReceipt": byte(PAYLOAD.AnchorReceipt) },
    without(doc.discriminants, "note"),
  );
  check("valid count", doc.valid.length, 2);
  const cases = {};
  for (const v of doc.valid) {
    const t = v.transaction;
    const receipt = signed(t.receipt_vector);
    check(`${v.name} sender`, "<receipt.executor>", t.sender);
    check(`${v.name} receiver`, ZERO32, t.receiver);
    const d = transaction(check, seed, id, "AnchorReceipt", ZERO32, t.amount, t.nonce, payload.receipt(cat(receipt.body, receipt.signature)));
    cases[v.name] = { receipt, ...d };
    check(v.name, d, v.expected);
  }
  check("encoding_only count", doc.encoding_only.length, 1);
  for (const v of doc.encoding_only) check(v.name, { amount_u128_le: uint(v.amount_decimal, 16) }, v.expected);
  check("invalid count", doc.invalid.length, 2);
  const wrong = {
    "transaction-signature-over-receipt-hash": (c) => sign(seed, c.receipt.hash),
    "transaction-signature-over-prehashed-payload": (c) => sign(seed, blake3(c.signing_payload)),
  };
  for (const v of doc.invalid) {
    const base = member(cases, v.base_vector);
    const signature = member(wrong, v.name)(base);
    check(`${v.name} signature`, signature, v.transaction_signature);
    check(
      v.name,
      {
        transaction_signature_verifies: strictRule(publicKey(seed), base.signing_payload, signature) === "valid",
        equals_receipt_signature: signature.equals(base.receipt.signature),
      },
      without(v.expected, "why"),
    );
  }
  const s = doc.serialized_transaction;
  check("serialized_transaction", wireTransaction(s.object), hex(member(cases, s.vector).full_transaction));
}

function nonceBoundaryV2(check, doc, context) {
  check("fixture_version", 2, doc.fixture_version);
  const id = chain(check, doc, context);
  const { seed, public: testKey, signed } = receipts(context);
  check("constants", { u64_max: U64_MAX, max_transaction_nonce: U64_MAX - 1n, u128_max: U128_MAX }, doc.constants);
  const widths = { tx_type: 1, sender: 32, receiver: 32, amount: 16, nonce: 8, payload: 1, signature: 64 };
  let at = 0;
  const offsets = Object.fromEntries(Object.entries(widths).map(([name, width]) => [name, (at += width) - width]));
  const f = doc.signing_formula;
  check("offsets", offsets, f.offsets_in_the_full_transaction);
  check("plain fields length", offsets.signature, f.plain_transaction_fields_length);
  check("plain signing payload length", DOMAIN.transaction.length + 32 + offsets.signature, f.plain_signing_payload_length);
  check("plain full length", at, f.plain_full_transaction_length);
  check(
    "discriminants",
    Object.fromEntries([
      ...Object.entries(TX_TYPE).map(([k, v]) => [k, byte(v)]),
      ...Object.entries(PAYLOAD).map(([k, v]) => [`TransactionPayload::${k}`, byte(v)]),
    ]),
    doc.discriminants,
  );

  const plain = {};
  check("plain count", doc.plain.length, 9);
  for (const v of doc.plain) {
    const t = v.transaction;
    check(`${v.name} sender`, "<test_key>", t.sender);
    const d = transaction(check, seed, id, t.tx_type, unhex(t.receiver, 32), t.amount, t.nonce, payload.none());
    plain[v.name] = { ...d, entry: { id: v.name, sender: hex(testKey), receiver: t.receiver, amount: t.amount, nonce: t.nonce } };
    check(v.name, d, v.expected);
  }
  check("anchor count", doc.anchor.length, 2);
  for (const v of doc.anchor) {
    const t = v.transaction;
    const receipt = signed(t.receipt_vector);
    check(`${v.name} sender`, "<receipt.executor>", t.sender);
    check(`${v.name} receiver`, ZERO32, t.receiver);
    check(v.name, transaction(check, seed, id, "AnchorReceipt", ZERO32, t.amount, t.nonce, payload.receipt(cat(receipt.body, receipt.signature))), v.expected);
  }

  check("sdk_input_domain count", doc.sdk_input_domain.length, 2);
  for (const v of doc.sdk_input_domain) {
    const n = integer(v.nonce);
    check(`${v.name} is outside u64`, n < 0n || n > U64_MAX, true);
  }
  malformed(check, doc.malformed_encodings, 6, isTransaction);

  check("invalid_signatures count", doc.invalid_signatures.length, 4);
  const other = unhex(doc.chain.other_chain_id, 32);
  const wrong = {
    "signature-from-another-transaction": () => member(plain, "transfer-amount-zero").transaction_signature,
    "signature-over-prehashed-payload": (b) => sign(seed, blake3(b.signing_payload)),
    "signature-over-the-bare-fields": (b) => sign(seed, b.transaction_fields),
    "signature-for-another-chain": (b) => sign(seed, txSigningPayload(other, b.transaction_fields)),
  };
  for (const v of doc.invalid_signatures) {
    const base = member(plain, v.base_vector);
    check(`${v.name} signature`, member(wrong, v.name)(base), v.transaction_signature);
    check(`${v.name} verdict`, strictRule(testKey, base.signing_payload, unhex(v.transaction_signature, 64)), "wrong-message");
  }

  check("state_transition count", doc.state_transition.length, 7);
  for (const v of doc.state_transition) {
    const accounts = v.pre.map((a) => [hex(key(a.address, "<test_key>", testKey)), { balance: BigInt(a.balance), nonce: BigInt(a.nonce) }]);
    let state = new State(new Map(accounts));
    const supply = state.supply();
    v.blocks.forEach((b, height) => {
      const entries = b.transactions.map((name) => member(plain, name).entry);
      const view = state.view();
      const results = entries.map((t) => view.apply(t));
      // A block fails at its first failing transaction, and then writes nothing.
      const index = results.findIndex((r) => r !== null && r !== "skipped");
      const outcome = index === -1 ? { outcome: "applied" } : { outcome: "rejected", error: results[index], index };
      if (index === -1) state = view.commit(entries);
      check(`${v.name} block ${height}`, outcome, without(b, "transactions", "note"));
    });
    check(`${v.name} supply`, state.supply(), supply.toString());
    const parties = new Set(v.blocks.flatMap((b) => b.transactions.flatMap((name) => [plain[name].entry.sender, plain[name].entry.receiver])));
    check(`${v.name} post names every party`, v.post.map((a) => hex(key(a.address, "<test_key>", testKey))).sort().join(), [...parties].sort().join());
    check(
      `${v.name} post`,
      v.post.map((a) => {
        const account = state.accounts.get(hex(key(a.address, "<test_key>", testKey)));
        return { address: a.address, ...(account === undefined ? { absent: true } : account) };
      }),
      v.post,
    );
  }
}

const STRICT_RULES = [
  "valid",
  "s-not-below-group-order",
  "key-small-order",
  "key-non-canonical",
  "key-not-a-point",
  "r-small-order",
  "r-non-canonical",
  "r-not-a-point",
  "cofactored-equation-only",
  "wrong-message",
];

function strictV2(check, doc, context) {
  check("fixture_version", 2, doc.fixture_version);
  const id = chain(check, doc, context);
  check("rules", STRICT_RULES, doc.rules);
  check("cases count", doc.cases.length, 19);
  check("rules the cases reach", [...new Set(doc.cases.map((c) => c.rule))].sort().join(), [...STRICT_RULES].sort().join());
  const inputs = receipts(context);
  for (const c of doc.cases) {
    let signer;
    let message;
    if (c.kind === "transaction") {
      const t = c.transaction;
      signer = unhex(t.sender, 32);
      const fields = txFields(t.tx_type, signer, unhex(t.receiver, 32), t.amount, t.nonce, payload.none());
      check(`${c.name} transaction_fields`, fields, c.transaction_fields);
      message = txSigningPayload(id, fields);
    } else if (c.kind === "receipt") {
      signer = unhex(c.receipt.executor, 32);
      const receipt = readReceipt(named(context.vectors("receipt/receipt-v1").valid, c.receipt.receipt_vector).receipt);
      message = blake3(receiptSigningPayload({ ...receipt, executor: signer }));
    } else throw new Refused(`unknown kind ${c.kind}`);
    check(`${c.name} public_key`, signer, c.public_key);
    check(`${c.name} message`, message, c.message);
    const rule = strictRule(signer, message, unhex(c.signature, 64));
    check(`${c.name} rule`, rule, c.rule);
    check(`${c.name} verdict`, rule === "valid" ? "valid" : "invalid", c.expected);
    if (rule === "valid" && signer.equals(inputs.public)) check(`${c.name} signed again`, sign(inputs.seed, message), c.signature);
  }
  check("malformed_lengths count", doc.malformed_lengths.length, 3);
  for (const c of doc.malformed_lengths) {
    const rule = strictRule(unhex(c.public_key), unhex(c.message), unhex(c.signature));
    check(`${c.name} rule`, rule, "malformed-length");
    check(`${c.name} verdict`, rule === "valid" ? "valid" : "invalid", c.expected);
  }
}

/** What a node holding only the genesis `g` does with an empty block of header `h`. */
const blockOutcome = (g, h, rule) =>
  // The order of RFC 0006 section 5: height, parent, transactions_root, (t), (u), (v).
  h.height !== "1" ? "BadHeight"
  : h.parent_hash !== hex(g.hash) ? "BadParent"
  : h.transactions_root !== hex(transactionsRoot([])) ? "TransactionsRootMismatch"
  : h.producer !== g.authority ? "UnauthorizedProducer"
  : rule !== "valid" ? "InvalidBlockSignature"
  : BigInt(h.timestamp) < BigInt(g.timestamp) ? "InvalidTimestamp"
  : h.state_root !== hex(stateRoot(g.root, changesBytes([]))) ? "StateRootMismatch"
  : "accepted";
const readHeader = (h) =>
  headerBytes({
    parent_hash: unhex(h.parent_hash, 32),
    state_root: unhex(h.state_root, 32),
    transactions_root: unhex(h.transactions_root, 32),
    timestamp: h.timestamp,
    height: h.height,
    producer: unhex(h.producer, 32),
  });

/**
 * The forms ed25519-strict-v2 holds for transactions only. In each case the
 * equation holds, so the encoding or the order is what refuses the signature.
 */
function strictReceiptBlockV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  check("cases", ["receipt-key-non-canonical", "receipt-r-non-canonical", "block-key-non-canonical"].join(), doc.cases.map((c) => c.name).join());
  for (const c of doc.cases) {
    let signer;
    let message;
    if (c.kind === "receipt") {
      signer = unhex(c.receipt.executor, 32);
      const receipt = readReceipt(named(context.vectors("receipt/receipt-v1").valid, c.receipt.receipt_vector).receipt);
      message = blake3(receiptSigningPayload({ ...receipt, executor: signer }));
    } else if (c.kind === "block") {
      const g = genesisBlock(context.devGenesisFile);
      signer = unhex(c.header.producer, 32);
      message = blockSigningHash(g.chain, readHeader(c.header));
      check(`${c.name} chain_id`, g.chain, c.chain_id);
      check(`${c.name} apply_block`, blockOutcome(g, c.header, c.rule), c.apply_block);
    } else throw new Refused(`unknown kind ${c.kind}`);
    const signature = unhex(c.signature, 64);
    const rule = strictRule(signer, message, signature);
    check(
      c.name,
      {
        public_key: signer,
        message,
        rule,
        expected: rule === "valid" ? "valid" : "invalid",
        equation_without_cofactor_holds: equationHolds(signer, message, signature),
      },
      {
        public_key: c.public_key,
        message: c.message,
        rule: c.rule,
        expected: c.expected,
        equation_without_cofactor_holds: c.equation_without_cofactor_holds,
      },
    );
  }
}

function blockSignatureV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  check("domain", domain(DOMAIN.block), doc.domain);
  const testKeys = doc.test_keys;
  check("dev authority key", { ed25519_seed: DEV_AUTHORITY_SEED, public_key: publicKey(DEV_AUTHORITY_SEED) }, without(testKeys.dev_authority, "source"));
  const otherSeed = unhex(testKeys.other.ed25519_seed, 32);
  check("other key", publicKey(otherSeed), testKeys.other.public_key);

  const chains = {};
  for (const [name, c] of Object.entries(doc.chains)) {
    const g = (chains[name] = genesisBlock(Buffer.from(c.genesis_file, "utf8")));
    check(
      `chain ${name}`,
      {
        chain_id: g.chain,
        authority: g.authority,
        genesis_timestamp: g.timestamp,
        genesis_state_root: g.root,
        genesis_block_encoding: g.encoding,
        genesis_block_hash: g.hash,
      },
      without(c, "genesis_file", "genesis_file_source"),
    );
  }
  check("chains", Object.keys(chains).join(), "dev,other");
  check("the dev chain is the committed file's", chainId(context.devGenesisFile), doc.chains.dev.chain_id);

  check("cases count", doc.cases.length, 24);
  for (const c of doc.cases) {
    const g = member(chains, c.chain);
    const h = c.header;
    const header = readHeader(h);
    const signature = unhex(c.producer_signature, 64);
    const message = blockSigningHash(g.chain, header);
    const encoding = blockBytes(header, [], signature);
    const rule = strictRule(unhex(h.producer, 32), message, signature);
    check(
      c.name,
      {
        header_encoding: header,
        signing_hash: message,
        block_encoding: encoding,
        block_hash: blake3(encoding),
        rule,
        expected: rule === "valid" ? "valid" : "invalid",
        apply_block: blockOutcome(g, h, rule),
      },
      {
        header_encoding: c.header_encoding,
        signing_hash: c.signing_hash,
        block_encoding: c.block_encoding,
        block_hash: c.block_hash,
        rule: c.rule,
        expected: c.expected,
        apply_block: c.apply_block,
      },
    );
    const seed = [DEV_AUTHORITY_SEED, otherSeed].find((s) => hex(publicKey(s)) === h.producer);
    if (rule === "valid" && seed !== undefined) check(`${c.name} signed again`, sign(seed, message), c.producer_signature);
  }
  check(
    "apply_block_outcomes",
    ["BadParent", "InvalidBlockSignature", "InvalidTimestamp", "UnauthorizedProducer", "accepted"],
    [...doc.apply_block_outcomes].sort(),
  );
  check("outcomes the cases reach", [...new Set(doc.cases.map((c) => c.apply_block))].sort(), [...doc.apply_block_outcomes].sort());
}

/** The keys, tasks, receipt and transactions of the chain of state-root-v1. */
function stateInputs(check, doc, context) {
  const address = {};
  for (const name of ["authority", "alice", "bob", "carol", "big", "submitter", "executor"]) {
    const k = member(doc.test_keys, name);
    address[name] = hex(publicKey(unhex(k.ed25519_seed, 32)));
    check(`key ${name}`, address[name], k.public_key);
  }
  // The task and receipt bytes come from their own files' inputs.
  const t = tasks(context);
  for (const name of ["canonical", "empty-spec"]) {
    const task = named(t.list, name);
    check(`task ${name}`, { task_id: task.id, encoding: task.bytes }, without(doc.tasks[name], "source"));
  }
  const bound = named(context.vectors("compute-task/anchor-binding-v2").vectors, "bound-named-executor");
  const body = receiptSigningPayload(readReceipt(bound.receipt));
  const receipt = { task_id: unhex(bound.receipt.task_id, 32), encoding: cat(body, sign(t.executorSeed, blake3(body))) };
  check("receipt", receipt, { task_id: doc.receipt.task_id, encoding: doc.receipt.encoding });

  const readTransaction = (x) => {
    const base = { id: x.id, sender: member(address, x.sender), amount: x.amount, nonce: x.nonce };
    if (x.type === "Transfer" || x.type === "Stake") return { ...base, receiver: member(address, x.receiver) };
    // Rules (b) and (l): these types move nothing.
    check(`${x.id} amount and receiver`, { amount: "0", receiver: null }, { amount: x.amount, receiver: x.receiver });
    if (x.type === "ComputeTask") {
      const task = named(t.list, x.task);
      return { ...base, receiver: null, entry: { kind: "01", key: hex(task.id), value: task.bytes } };
    }
    if (x.type === "AnchorReceipt") return { ...base, receiver: null, entry: { kind: "02", key: hex(receipt.task_id), value: receipt.encoding } };
    throw new Refused(`unknown type ${x.type}`);
  };
  return { address, readTransaction };
}

function stateRootV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  check("domain", domain(DOMAIN.state), doc.domain);
  const { address, readTransaction } = stateInputs(check, doc, context);
  const nameOf = (a) => Object.keys(address).find((n) => address[n] === a) ?? `no name for ${a}`;

  const g = genesisBlock(Buffer.from(doc.genesis.file, "utf8"));
  check("the file names the test authority", g.authority, address.authority);
  check(
    "genesis",
    {
      chain_id: g.chain,
      allocations: g.allocations.map((a) => ({ account: nameOf(a.address), ...a })),
      allocations_encoding: g.allocationsEncoding,
      state_root: g.root,
    },
    without(doc.genesis, "file", "note"),
  );

  const listed = (changes) =>
    changes.map((c) => ({
      kind: c.kind,
      key: c.key,
      value: c.value,
      ...(c.account === null ? {} : { account: nameOf(c.key), balance: c.account.balance, nonce: Number(c.account.nonce) }),
    }));

  let state = new State(new Map(g.allocations.map((a) => [a.address, { balance: BigInt(a.amount), nonce: 0n }])));
  let root = g.root;
  const supply = state.supply().toString();
  const placed = new Map();
  check("blocks count", doc.blocks.length, 9);
  doc.blocks.forEach((b, i) => {
    check(`${b.name} height`, i + 1, b.height);
    const view = state.view();
    const block = b.transactions.map((x) => {
      const seen = placed.get(x.id);
      if (seen !== undefined) check(`${x.id} repeat_of`, `block ${seen.height}`, x.repeat_of);
      const entry = seen === undefined ? readTransaction(x) : seen.entry;
      check(`${b.name} ${x.id} is skipped`, view.apply(entry), x.skipped ? "skipped" : null);
      return entry;
    });
    for (const entry of block) if (!placed.has(entry.id)) placed.set(entry.id, { height: b.height, entry });
    const changes = view.changes();
    const encoding = changesBytes(changes);
    check(`${b.name} changes`, listed(changes), b.changes);
    check(`${b.name} changes_encoding`, encoding, b.changes_encoding);
    check(`${b.name} parent_state_root`, root, b.parent_state_root);
    root = stateRoot(root, encoding);
    check(`${b.name} state_root`, root, b.state_root);
    state = view.commit(block);
    check(`${b.name} supply`, state.supply(), supply);
  });
  check("transactions placed", placed.size, 10);

  const p = doc.production;
  check("production height", doc.blocks.length + 1, p.height);
  check("candidates count", p.candidates.length, 5);
  const view = state.view();
  for (const c of p.candidates) {
    const error = view.apply(readTransaction(c));
    check(`candidate ${c.id}`, { included: error === null, ...(error === null ? {} : { reason: error }) }, { included: c.included, ...("reason" in c ? { reason: c.reason } : {}) });
  }
  const changes = view.changes();
  check("production changes", listed(changes), p.changes);
  check("production changes_encoding", changesBytes(changes), p.changes_encoding);
  check("production parent_state_root", root, p.parent_state_root);
  check("production state_root", stateRoot(root, changesBytes(changes)), p.state_root);
}

/**
 * Exact copies of the transactions of state-root-v1 other than a Transfer, in
 * one block proposed after its block `after_block`.
 */
function repeatedTransactionsV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  check("chain", "state/state-root-v1", doc.chain);
  const chainDoc = context.vectors(doc.chain);
  const inputs = stateInputs(check, chainDoc, context);
  const g = genesisBlock(Buffer.from(chainDoc.genesis.file, "utf8"));
  const read = new Map();
  for (const b of chainDoc.blocks) for (const x of b.transactions) if (!read.has(x.id)) read.set(x.id, { type: x.type, entry: inputs.readTransaction(x) });
  const entryOf = (id) => {
    if (!read.has(id)) throw new Refused(`unknown transaction ${id}`);
    return read.get(id).entry;
  };

  /** The state and the root after block `height` of the chain. */
  const at = (height) => {
    if (!Number.isInteger(height) || height < 0 || height > chainDoc.blocks.length) throw new Refused(`no block ${height}`);
    let state = new State(new Map(g.allocations.map((a) => [a.address, { balance: BigInt(a.amount), nonce: 0n }])));
    let root = g.root;
    for (const b of chainDoc.blocks.slice(0, height)) {
      const view = state.view();
      const entries = b.transactions.map((x) => entryOf(x.id));
      if (entries.some((t) => ![null, "skipped"].includes(view.apply(t)))) throw new Refused(`block ${b.height} does not apply`);
      root = stateRoot(root, changesBytes(view.changes()));
      state = view.commit(entries);
    }
    return { state, root };
  };

  check("cases count", doc.cases.length, 7);
  for (const c of doc.cases) {
    const { state, root } = at(c.after_block);
    check(`${c.name} type`, read.get(c.transactions.at(-1))?.type ?? null, c.type);
    const view = state.view();
    const results = c.transactions.map((id) => view.apply(entryOf(id)));
    // A block fails at its first failing transaction, and then writes nothing.
    const index = results.findIndex((r) => r !== null && r !== "skipped");
    const outcome =
      index === -1
        ? { outcome: "applied", skipped: results.filter((r) => r === "skipped").length, state_root: stateRoot(root, changesBytes(view.changes())) }
        : { outcome: "rejected", error: results[index], index };
    check(c.name, { parent_state_root: root, ...outcome }, without(c, "name", "type", "after_block", "transactions", "note"));
  }
}

function computeTaskRpcV3(check, doc, context) {
  check("fixture_version", 3, doc.fixture_version);
  const id = chain(check, doc, context);
  const seeds = [receipts(context).seed, tasks(context).executorSeed];
  /** Decodes the JSON form, and signs the same fields again. */
  const signedAgain = (name, object) => {
    const fields = wireFields(object);
    const seed = seeds.find((s) => publicKey(s).equals(wireHex(object.sender, 32)));
    if (seed === undefined) throw new Refused(`${name}: no test key for the sender`);
    const signature = sign(seed, txSigningPayload(id, fields));
    check(`${name} signature`, wire(signature), object.signature);
    return cat(fields, signature);
  };
  check("transactions count", doc.transactions.length, 3);
  const known = {};
  for (const v of doc.transactions) {
    const task = named(tasks(context).list, v.task_vector);
    const full = (known[v.name] = signedAgain(v.name, v.object));
    check(`${v.name} payload`, hex(wirePayload(v.object.payload)), hex(payload.task(task.bytes)));
    check(
      v.name,
      { task_id: task.id, full_transaction: full, transaction_hash: blake3(full), execution_spec_length: task.fields.execution_spec.length },
      v.expected,
    );
  }

  const b = wireBlock(doc);
  const objects = doc.block.object.body.transactions;
  check("block transactions count", objects.length, 3);
  objects.forEach((t, i) => signedAgain(`block transaction ${i}`, t));
  const bound = named(context.vectors("compute-task/anchor-binding-v2").vectors, "bound-named-executor");
  known["bound-named-executor"] = unhex(bound.expected.full_transaction);
  known.transfer = objects[0].tx_type === "Transfer" ? b.transactions[0] : Buffer.alloc(0);
  check("block transactions", b.transactions.map(hex), doc.block.transactions.map((name) => hex(member(known, name))));
  const message = blockSigningHash(id, b.header);
  const signature = sign(DEV_AUTHORITY_SEED, message);
  check(
    "block",
    {
      transaction_hashes: b.transactions.map(blake3),
      transactions_root: transactionsRoot(b.transactions),
      header_encoding: b.header,
      signing_hash: message,
      producer: publicKey(DEV_AUTHORITY_SEED),
      producer_signature: signature,
    },
    doc.block.expected,
  );
  check("block object transactions_root", wire(transactionsRoot(b.transactions)), doc.block.object.header.transactions_root);
  check("block object producer", wire(publicKey(DEV_AUTHORITY_SEED)), doc.block.object.header.producer);
  check("block object signature", wire(signature), doc.block.object.producer_signature);

  check("unknown_variant count", doc.unknown_variant.examples.length, 3);
  for (const e of doc.unknown_variant.examples) {
    let refused = false;
    try {
      wirePayload(e.payload);
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      refused = true;
    }
    check(`unknown variant ${JSON.stringify(e.payload)} is refused`, refused, true);
  }
  check("unknown_variant code", { submit_transaction_error_code: -32602 }, doc.unknown_variant.expected);
}

function transactionLocationV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  const b = wireBlock(context.vectors("rpc/compute-task-rpc-v3"));
  const id = chainId(context.devGenesisFile);
  const blockHash = wire(blake3(b.encoding));
  check("chain_id", wire(id), doc.chain_id);
  check("block", { height: b.height, encoded_length: b.encoding.length, block_hash: blockHash }, without(doc.block, "note", "source"));
  const request = (n, hash) => ({ jsonrpc: "2.0", id: n, method: "get_transaction_location", params: { hash } });
  check("included count", doc.included.length, b.transactions.length);
  doc.included.forEach((c, i) => {
    const hash = wire(blake3(b.transactions[i]));
    check(`${c.name} request`, request(i + 1, hash), c.request);
    const result = { status: "INCLUDED", transaction_hash: hash, chain_id: wire(id), block_height: b.height, block_hash: blockHash, position: i };
    check(`${c.name} response`, { jsonrpc: "2.0", id: i + 1, result }, c.response);
  });
  const unknown = doc.unknown.request.params.hash;
  check("the unknown hash is well formed", HEX32.test(unknown), true);
  check("the unknown hash names no transaction", b.transactions.some((t) => wire(blake3(t)) === unknown), false);
  check("unknown request", request(b.transactions.length + 1, unknown), doc.unknown.request);
  check(
    "unknown response",
    { jsonrpc: "2.0", id: b.transactions.length + 1, result: { status: "UNKNOWN", transaction_hash: unknown, chain_id: wire(id) } },
    doc.unknown.response,
  );
  check("malformed_code", -32602, doc.malformed_code);
  const wellFormed = (p) => isObject(p) && Object.keys(p).join() === "hash" && typeof p.hash === "string" && HEX32.test(p.hash);
  check("the rule accepts the unknown request", wellFormed(doc.unknown.request.params), true);
  check("malformed_params count", doc.malformed_params.length, 22);
  for (const c of doc.malformed_params) check(`malformed ${c.name}`, wellFormed(c.params ?? null), false);
  check(
    "errors",
    ["NOT_READY", "STORAGE_UNAVAILABLE", "INDEX_CORRUPT", "INDEX_INCONSISTENT"].map((reason) => ({ code: -32603, reason })),
    doc.errors.map(({ code, reason }) => ({ code, reason })),
  );
  check("unsupported code", -32601, doc.unsupported.code);
}

function chainInfoRpcV1(check, doc, context) {
  check("fixture_version", 1, doc.fixture_version);
  const wellFormed = (r) =>
    isObject(r) &&
    Object.keys(r).sort().join() === "authorities,chain_id,genesis_hash" &&
    [r.chain_id, r.genesis_hash].every((v) => typeof v === "string" && HEX32.test(v)) &&
    Array.isArray(r.authorities) &&
    r.authorities.length === 1 &&
    typeof r.authorities[0] === "string" &&
    HEX32.test(r.authorities[0]);
  check("chains", Object.keys(doc.chains).join(), "dev,other");
  check("the dev chain is the committed file's", context.devGenesisFile, hex(Buffer.from(doc.chains.dev.genesis_file, "utf8")));
  for (const [name, c] of Object.entries(doc.chains)) {
    const g = genesisBlock(Buffer.from(c.genesis_file, "utf8"));
    check(name, { chain_id: wire(g.chain), genesis_hash: wire(g.hash), authorities: [`0x${g.authority}`] }, c.result);
    check(`${name} is well formed`, wellFormed(c.result), true);
  }
  const twin = wireHex(doc.prefix_twin.chain_id, 32);
  const of = wireHex(member(doc.chains, doc.prefix_twin.of).result.chain_id, 32);
  check("prefix_twin", cat(of.subarray(0, 8), Buffer.alloc(24)), hex(twin));
  check("invalid_results count", doc.invalid_results.length, 23);
  for (const c of doc.invalid_results) check(`invalid ${c.name}`, wellFormed(c.result), false);
  check(
    "unsupported",
    { jsonrpc: "2.0", id: 1, error: { code: -32601, message: "Method not found: get_chain_info" } },
    doc.unsupported.response,
  );
}

export const DERIVED = [
  { name: "receipt/receipt-v1", comparisons: 56, family: receiptV1 },
  { name: "account/account-v1", comparisons: 29, family: accountV1 },
  { name: "genesis/genesis-v1", comparisons: 96, family: genesisV1 },
  { name: "compute-task/compute-task-v2", comparisons: 120, family: computeTaskV2 },
  { name: "compute-task/anchor-binding-v2", comparisons: 104, family: anchorBindingV2 },
  { name: "transaction/anchor-receipt-v2", comparisons: 49, family: anchorReceiptV2 },
  { name: "transaction/nonce-boundary-v2", comparisons: 290, family: nonceBoundaryV2 },
  { name: "signature/ed25519-strict-v2", comparisons: 117, family: strictV2 },
  { name: "signature/ed25519-strict-receipt-block-v1", comparisons: 19, family: strictReceiptBlockV1 },
  { name: "block/block-signature-v1", comparisons: 208, family: blockSignatureV1 },
  { name: "state/state-root-v1", comparisons: 238, family: stateRootV1 },
  { name: "state/repeated-transactions-v1", comparisons: 57, family: repeatedTransactionsV1 },
  { name: "rpc/compute-task-rpc-v3", comparisons: 48, family: computeTaskRpcV3 },
  { name: "rpc/transaction-location-v1", comparisons: 88, family: transactionLocationV1 },
  { name: "rpc/chain-info-rpc-v1", comparisons: 42, family: chainInfoRpcV1 },
];

// What no comparison depends on, one pattern per reason. Each pattern must
// match at least one such field, and `listed` pins how many fields there are,
// so that a field which stops being compared is noticed.
const TEXT = [/^\.(purpose|supersedes|derivation|authority|conventions)\b|\.(note|warning|source)$/, "text about the file or the case"];
const LABEL = [/\.name$/, "the name of a case"];
const REFUSED = "the input of a case that must be refused: another refused input would do as well";

export const NOT_COMPARED = {
  "receipt/receipt-v1": {
    listed: 45,
    patterns: [
      TEXT,
      LABEL,
      [/^\.(receipt_spec$|rules\.)|\.proves$/, "a rule or a purpose stated in words"],
      [/^\.invalid\[\]\.receipt\./, REFUSED],
    ],
  },
  "account/account-v1": {
    listed: 25,
    patterns: [
      TEXT,
      LABEL,
      [/^\.layout\.formula$|\.reason$/, "a rule or a reason stated in words"],
      [/^\.malformed_encodings\[\]\.hex$/, REFUSED],
    ],
  },
  "genesis/genesis-v1": { listed: 62, patterns: [TEXT, LABEL, [/^\.invalid\[\]\.file_hex$/, REFUSED]] },
  "compute-task/compute-task-v2": {
    listed: 58,
    patterns: [
      TEXT,
      LABEL,
      [
        /^\.(chain\.(chain_id_source|other_chain_id_use)|commitment_invariants\..*|envelope\.(encoding|task_id)|signing_formula\..*)$|\.reason$/,
        "a rule or a reason stated in words",
      ],
      [/^\.(envelope\.task_id_is_not_a_field|identity\.(same_envelope_same_id|nonce_changes_task_id))$/, "a property stated as a boolean"],
      [/^\.tasks\[\]\.task\.execution_spec\.byte$/, "the byte that is repeated zero times"],
    ],
  },
  "compute-task/anchor-binding-v2": {
    listed: 41,
    patterns: [TEXT, LABEL, [/^\.(chain\.(chain_id_source|other_chain_id_use)|binding_rules\..*)$|\.reason$/, "a rule or a reason stated in words"]],
  },
  "transaction/anchor-receipt-v2": {
    listed: 59,
    patterns: [
      TEXT,
      LABEL,
      [
        /^\.(chain\.(chain_id_source|other_chain_id_use)|anchoring_invariants\..*|signing_formula\..*|two_signature_domains\..*|json_wire\..*)$|\.(why|amount_note)$/,
        "a rule or a reason stated in words",
      ],
    ],
  },
  "transaction/nonce-boundary-v2": {
    listed: 73,
    patterns: [
      TEXT,
      LABEL,
      [/^\.(chain\.(chain_id_source|other_chain_id_use)|signing_formula\.[a-z_]+)$|\.(reason|outcome)$/, "a rule or a reason stated in words"],
      [/^\.(malformed_encodings\[\]\.hex|sdk_input_domain\[\]\.nonce)$/, REFUSED],
    ],
  },
  "signature/ed25519-strict-v2": {
    listed: 76,
    patterns: [
      TEXT,
      LABEL,
      [/^\.chain\.chain_id_source$/, "a rule or a reason stated in words"],
      [/^\.cases\[\]\.signature$|^\.malformed_lengths\[\]\.(public_key|message|signature)$/, REFUSED],
    ],
  },
  "signature/ed25519-strict-receipt-block-v1": { listed: 8, patterns: [TEXT] },
  "state/repeated-transactions-v1": { listed: 23, patterns: [TEXT, LABEL] },
  "block/block-signature-v1": { listed: 68, patterns: [TEXT, LABEL, [/\.genesis_file_source$/, "where the file comes from"]] },
  "state/state-root-v1": {
    listed: 53,
    patterns: [
      TEXT,
      LABEL,
      [/\.id$/, "the name of a transaction no later block repeats"],
      [/^\.production\.candidates\[\]\.(amount|nonce)$/, REFUSED],
    ],
  },
  "rpc/compute-task-rpc-v3": {
    listed: 29,
    patterns: [
      TEXT,
      LABEL,
      [/^\.(chain\.(chain_id_source|other_chain_id_use)|old_client_note)$/, "a rule or a reason stated in words"],
      [/^\.unknown_variant\.examples\[\]\.payload\b/, REFUSED],
    ],
  },
  "rpc/transaction-location-v1": {
    listed: 89,
    patterns: [TEXT, LABEL, [/\.condition$/, "a rule or a reason stated in words"], [/^\.malformed_params\[\]\.params\b/, REFUSED]],
  },
  "rpc/chain-info-rpc-v1": {
    listed: 128,
    patterns: [
      TEXT,
      LABEL,
      [/\.(purpose|genesis_file_source)$/, "a rule or a reason stated in words"],
      [/^\.invalid_results\[\]\.result\b/, REFUSED],
    ],
  },
};
