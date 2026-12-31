// Laboratory only: writes controlled variants of private_transport.rs.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
const DIR = "crates/mbongo-compute/tests/";
const oldText = execFileSync("git", ["show", "e763c79f0de07a6f7cee1011bac92c448a11c8ca:" + DIR + "private_transport.rs"], { encoding: "utf8", maxBuffer: 1 << 24 });
const newText = readFileSync(DIR + "private_transport.rs", "utf8");
const once = (t, a, b) => { if (t.split(a).length !== 2) throw new Error("not once: " + a); return t.replace(a, () => b); };
const REAL = "    let real = s.client().await.unwrap().capabilities().await.unwrap();\n";
const COUNT = "from_fn(move |r: Request, next: Next| {\n        counter.fetch_add(1, Ordering::SeqCst);\n";
const FN = /\/\/\/ Where the first request is[\s\S]*?\n}\n/.exec(newText)[0];
const traced = (t) => once(t, COUNT, COUNT + '        eprintln!("LAB served {} {}", r.method(), r.uri().path());\n');
const LATE = REAL + "    tokio::time::sleep(Duration::from_millis(300)).await;\n";
const HELD = "    let held = s.client().await.unwrap();\n    let real = held.capabilities().await.unwrap();\n";
const PLACE = '    let served = s.served();\n    set(Attack::ChangeSent(sent - 10));\n';
const say = '    eprintln!("LAB JOB: sent={sent}, changed byte={}, first request={:?}", sent - 10, first_request(&s.evil.up.lock().unwrap()[0]));\n';
let old = once(traced(oldText), PLACE, say + PLACE);
old = once(old, "impl Evil {\n    async fn identity(", FN.replaceAll("Range<usize>", "std::ops::Range<usize>") + "\nimpl Evil {\n    async fn identity(");
const out = {
  lab_old_as_is: old,
  lab_old_goodbye_in: once(old, REAL, LATE),
  lab_old_goodbye_out: once(old, REAL, HELD),
  lab_new_as_is: newText,
  lab_new_goodbye_in: once(newText, REAL, LATE),
  // The change is not made: as if the changed request had been accepted.
  lab_new_mutant_accepted: once(newText, "set(Attack::ChangeSent(place));", "set(Attack::None);"),
  // The change is made behind the first request, which is served.
  lab_new_mutant_place: once(newText, ".end - 10;", ".end + 14;"),
};
for (const [name, body] of Object.entries(out)) writeFileSync(`${DIR}${name}.rs`, body);
console.log(Object.keys(out).join(" "));
