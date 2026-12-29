# Standards checklist

The smell baseline, the cross-platform checklist and the test check for the Standards axis of a review. Code review and self-review in Build use the same list.

On top of whatever the repo documents, the Standards axis always carries the **smell baseline** below: a fixed set of Fowler code smells (_Refactoring_, ch.3) that applies even when a repo documents nothing. Three rules bind it:

- **The repo overrides.** A documented repo standard always wins; where it endorses something the baseline would flag, suppress the smell. A documented "keep it simple" or "avoid abstractions without a concrete benefit" standard likewise suppresses smells whose fix adds a type or an extraction (Primitive Obsession, Duplicated Code, Data Clumps, Repeated Switches), unless you name the concrete harm below.
- **Always a judgement call.** Each smell is a labelled heuristic ("possible Feature Envy"), never a hard violation. Like any standard here, skip anything tooling already enforces.
- **Only with a concrete harm.** Report a smell only when you can name the concrete harm it causes in this diff: a bug risk, a reader being misled, or duplicated logic in the diff that one future change would have to edit in several places. Leave out a smell without a named harm, one you would call weak or minor, and one the repo suppresses; do not mention it as a note either.

Each smell reads *what it is* → *how to fix*; match it against the diff:

- **Mysterious Name**: a function, variable, or type whose name doesn't reveal what it does or holds. → rename it; if no honest name comes, the design's murky.
- **Duplicated Code**: the same logic shape appears in more than one hunk or file in the change. → extract the shared shape, call it from both.
- **Feature Envy**: a method that reaches into another object's data more than its own. → move the method onto the data it envies.
- **Data Clumps**: the same few fields or params keep travelling together (a type wanting to be born). → bundle them into one type, pass that.
- **Primitive Obsession**: a primitive or string standing in for a domain concept that deserves its own type. → give the concept its own small type.
- **Repeated Switches**: the same `switch`/`if`-cascade on the same type recurs across the change. → replace with polymorphism, or one map both sites share.
- **Shotgun Surgery**: one logical change forces scattered edits across many files in the diff. → gather what changes together into one module.
- **Divergent Change**: one file or module is edited for several unrelated reasons. → split so each module changes for one reason.
- **Speculative Generality**: abstraction, parameters, or hooks added for needs the spec doesn't have. → delete it; inline back until a real need shows.
- **Message Chains**: long `a.b().c().d()` navigation the caller shouldn't depend on. → hide the walk behind one method on the first object.
- **Middle Man**: a class or function that mostly just delegates onward. → cut it, call the real target direct.
- **Refused Bequest**: a subclass or implementer that ignores or overrides most of what it inherits. → drop the inheritance, use composition.

The Standards axis also carries a **cross-platform checklist**, with the same three rules (a finding needs a concrete harm, usually a failure on another platform), applied only when the project targets more than one platform (more than one operating system, or a platform-gated build). Match it against the diff:

- **Paths**: hard-coded separators or paths built by string concatenation instead of per component; absolute or home-relative paths assumed to exist.
- **Permissions**: file modes, executable bits, symlinks, or Unix-only APIs used without a guard or an equivalent on the other platforms.
- **Platform-gated code**: a `cfg`, `#ifdef`, or `os.name` branch where code, imports, or variables are used in one branch only (unused or missing on the other platform), or where one platform's branch is never compiled or run by the checks.
- **Line endings**: text compared, hashed, or written assuming `\n`, or files whose line endings the diff changes.
- **Case sensitivity**: file names that differ only by case, or lookups that assume a case-sensitive file system.
- **Shell and processes**: shell syntax, quoting, program names, `PATH` lookup, or signals that differ between shells and operating systems.

## Tests

The Standards axis also carries one check on tests, with the same three rules:

- **Mock drift**: a boundary mock returns, raises, writes or accepts something the real dependency never would, so the test passes against behaviour that doesn't exist. → take the mock's behaviour from a recorded response, the dependency's docs or types, or a contract test. The harm to name is specific: the mocked behaviour, and the source that shows the real dependency differs. "This test uses a mock" is not a finding.
