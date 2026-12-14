# Lazy analysis: initial scalar subset

Ordinary top-level functions, including explicitly `pure fn`, with plain
`int`/`isize`/`usize`/`float`/`f32`/`f64`/`bool`/`str`/fixed-width integer
parameters and a supported value or `void` return type, and bodies containing
those parameters, literals, previously defined `int`/`float`/`bool`/`str` global
constants, simple operators, returns, `if`/`else`/`while`/`for`/`break`/`continue`
control flow, restricted local
`let` and `const` bindings, selected scalar intrinsics, and direct calls to
previously defined scalar functions or `pure` scalar prototypes are registered
without semantic analysis of the body. Supported intrinsics are `@abs`, `@clz`,
`@ctz`, `@pop_count`, `@byte_swap`, `@bit_reverse`, `@likely`, `@unlikely`,
`@min`, `@max`, `@rotl`, `@rotr`, `@sat_add`, `@sat_sub`, `@wrap_add`,
`@wrap_sub`, `@wrap_mul`, `@overflow_add`, `@overflow_sub`, `@overflow_mul`,
`@div_trunc`, `@div_floor`, `@div_exact`, `@mod_floor`, `@sqrt`, `@fma`,
`@clamp`, `@select`, `@fast_math`, `@ulp_bound`, `@black_box`, `@cpu_has`,
`@comptime_hash`, `@comptime_wyhash`, `@comptime_crc32`, `@comptime_sha256_u64`,
`@comptime_hex`, `@comptime_upper`, `@comptime_lower`, `@comptime_trim`, and
`@semver_pack`, `@comptime_concat`, `@comptime_eval`, `@comptime_assert`,
`@compile_error`, and `@unreachable`. Assertion and explicit compile-error
diagnostics in eligible bodies are delayed until materialization. The deterministic
compile-time string transforms and hashes still require compile-time strings when their bodies are materialized.
`@comptime_wyhash` accepts one or two arguments and retains the ordinary
parser's existing fallback to seed zero for a non-constant second argument.
Supported zero-argument intrinsics expose the target, CPU, optimization tier,
compiler version, source location (`@file`, `@line`, `@column`, `@fn_name`),
and `@is_comptime`. They use the original function and source context.
`@has_fn`, `@has_const`, `@has_type`, and `@option_or` capture the relevant
function, constant, and concrete-type environment at definition time, including
nested materialization. Simple struct and enum reflection with already defined
targets and literal selectors is also supported inside eligible expression and
statement templates. Reflection on previously defined functions is also supported
in expression templates with fixed function names, including nested templates;
parameterized name positions in expression templates remain eager. The same fixed
reflection forms are also supported in eligible scalar type-query value
expressions, including bounded nested templates; richer forms remain eager. If a template, formatting
interpolation, typed `@fn`, or type query materializes a deferred function from
the original source and that function fails, its diagnostic retains its original
span and code through those expansion layers. Errors originating in generated
source still use the existing expansion-site mapping. This tracks original-source
identity, not a general source map: imported/generated source and all other
expansion paths require further audit. `Diagnostic` now carries a hidden public
provenance field; downstream Rust code constructing it with struct literals must
initialize that field (using `Diagnostic::error` avoids this compatibility issue).
Simple type and layout queries such as
`@size_of(u8)`, `@is_float(f32)`, and `@type_eq(int, bool)` are also deferred
with explicit supported primitive types, local values, literals, or parenthesized
previously defined scalar/string constants, including bare globals when their
value binding is unambiguous at definition. Simple unary `-`, `not`, and `~`
expressions over those values are supported. Named primitive, constant, and
value-versus-type bindings are captured against later shadowing. Scalar value
expressions using supported operators, known direct calls, and selected nested
scalar, string and declaration-query intrinsics are also deferred when their
value-versus-type resolution is unambiguous. Parenthesized calls to expression
`@fn` templates containing supported scalar, string, location, interval, or
declaration-query builtins and other eligible expression templates are supported
in these value expressions; free names and declaration-query contexts are captured
in the caller's scope. Template graphs are checked for cycles and bounded in depth
and size. Simple type queries over primitive types, unambiguous named scalar
width types and values, as well as scalar casts to those types, are supported
inside these templates. Queries over scalar expressions with supported operators,
direct calls and selected nested builtin value intrinsics are also supported.
Their bindings and value-versus-type decisions are captured before later
shadowing. Queries inside nested templates can additionally call leaf expression
`@fn` templates whose bodies contain supported builtins but no user-template
calls; their bindings and declaration context are captured too. Deeper template
calls within such queries, further type queries in their arguments, generated
declarations, and other richer intrinsic forms fall back to the eager parser.
Nested compile-time errors and
`@embed_str` follow the same materialization-time policy. `@interval_lo` and
`@interval_hi` accept the simpler values. User types and unsupported expression
forms stay eager for these queries. These supported queries may also
appear in `for` range bounds. Argument counts are checked before
deferral. Intrinsic argument lookahead is
limited to 1024 tokens per invocation; larger expressions use the eager parser
instead. Scalar casts (`@int_cast`, `@float_cast`, `@truncate`, `@bit_cast`)
accept simple primitive target types. Reflection on already defined functions,
structs, and enums supports simple name and literal-selector arguments; unknown
or more complex references fall back to eager parsing. Scalar-only string
scanners, magic division, multiply-high, `@static_str_map`, and file embedding
also support deferred bodies. The v10 scalar intrinsic helpers for ASCII/UTF-8,
bitsets, alignment, zigzag/LEB128, instruction encodings, packing and hash
combining can be deferred only after their named helper has already been
materialized with an eligible scalar signature. Already-specialized typed
`@fn` calls may also appear inside those helper arguments when runtime proof and
the other typed-call restrictions hold. Their first use remains eager
because it creates a globally visible function; unsupported helper collisions
and incomplete prototypes also stay eager. Embedded files are read when the function is
materialized, not when it is declared. `@regex_match` and `@regex_find` support
both constant and runtime text; runtime forms generate their helpers when the
body is materialized. Existing shadowing of their internal string functions
keeps the body eager; later shadowing is isolated during helper generation.
`@perfect_hash` also supports runtime keys; its table keys must still be
compile-time strings, as on the ordinary path. Its generated helper uses the
same shadowing safeguards. `@fmt`, `@print_fmt`, and `@println_fmt` support
literal or captured-constant templates with scalar interpolations, including
local bindings, previously defined scalar constants, operators, and direct
eligible calls. Referenced global values and call bindings are captured at the
function definition; richer interpolations fall back to eager parsing. User-defined
expression `@fn` templates are deferred for supported scalar expressions,
including free local values, previously defined scalar constants, direct known
calls, supported nested expression templates, and selected numeric, interval,
string, target, source-location, declaration-query and assertion intrinsics.
Literal or captured-constant `@fmt`/`@print_fmt`/`@println_fmt` in expression
templates capture supported interpolation names in the caller's scope; a template
parameter used as the format argument itself still falls back to eager analysis.
Literal or captured-constant regex and perfect-hash expressions are also supported
in expression templates and supported scalar type-query expressions, including
through preflighted template calls. Expression templates also support runtime
regex text and perfect-hash keys, including substituted scalar parameters; existing
collisions with helper dependencies remain eager. The same runtime forms are
supported in eligible scalar type-query expressions, including preflighted template
calls; their generated helpers retain declaration order and visibility. Inside supported templates, type queries accept builtin type keywords, scalar
literals, expression-template parameters, local values, scalar constants and
unambiguous named scalar width types, including scalar expressions with operators and known direct calls when
their value-versus-type interpretation is unambiguous; scalar casts accept
builtin and unambiguous named scalar destinations. The bindings and value-versus-type resolution are
captured before later shadowing. User-defined types
and richer type-query forms still fall back to eager analysis. Declaration queries use
the caller function's definition-time context, including through nested
`@fn` expansions. `@has_fn` also sees helpers created earlier while materializing
the same body, while hiding unrelated later declarations. A query for an internal
regex, perfect-hash, or typed-`@fn` helper name materializes earlier deferred
bodies that may use the shared hygiene counter, in declaration order. Later
macro/template expansions and helper generation likewise force earlier possible
counter users first, so generated names remain stable. This conservative ordering
can surface diagnostics from otherwise unused functions; bodies without a counter
use are not forced by it. `@embed_str` reads
its file at materialization, and compile-time
assertions/errors in an unused deferred function are not executed. Free names
are bound at the template's call site, not its declaration or an outer template's
parameters. Statement `@fn` templates can also be deferred for bounded
sequences of assignments and hygienic scalar local declarations, including
supported primitive and scalar width annotations. Bare nested blocks and local
`const` bindings without collisions are also supported; local `const` names are
not hygienically renamed by the existing expander, so collisions stay eager.
Constantness is checked on materialization. Bounded `if`/`else`, `while`,
and range `for` blocks over supported scalar conditions, bounds and statements
are also supported. Statement templates may contain bare `return` or `return`
with a supported scalar expression, including inside nested blocks and nested
statement templates. The return type and other semantics are checked on
materialization. `break` and `continue` in templates remain eager: the current
expander serializes these tokens as identifiers, so accepting them as loop
control in preflight would change the existing behavior. `for` bounds resolve before the induction variable is bound,
which is scoped to the loop body. Calls to supported nested statement templates
are handled with shared depth and work limits. Supported builtin intrinsics may
also be used as statements or in assignments, including literal/captured-constant
format templates with supported scalar interpolations. Standalone calls to known
scalar functions are supported too; existing macro collisions remain eager and
call effects and diagnostics are checked when the body is materialized. Nested hygienic locals use
distinct speculative names, including when their original names overlap; recursion
and explicit references to generated hygiene names fall back to eager parsing.
Scalar expression arguments use the language's unparenthesized textual substitution
rules; unused arguments are not evaluated. Bindings and declaration-query context in that expansion are
captured at the caller. Ambiguous bare-name conditions, explicit references to
generated hygiene names, parameter bindings used as local declarations, and
other complex statement templates remain eager. Recursion, excessive nesting or scanning work, unknown names and richer
nested intrinsics also fall back to eager analysis. Typed `@fn` calls normally
remain eager: the first runtime specialization captures then-current constants
and its name is visible to `@has_fn`. For an ordinary scalar function consisting
only of `return @typed(caller_parameters)`, the compiler can prepare that first
helper at the original declaration point and defer the caller. This applies only
to primitive typed signatures, non-comptime parameters and a single scalar
return in the helper, with no calls, templates or unknown names. The helper is
not deferred past its original point: the original constant context, name
visibility and symbol collisions remain observable. Semantic errors in the
caller may be delayed; helper errors follow the ordinary helper parser. Other
first-specialization forms remain eager. A separate exception is an ordinary scalar
function whose entire body is a supported scalar return expression containing
up to 16 `@typed(arguments)` calls, including grouping parentheses or nesting
inside known ordinary scalar calls and selected scalar numeric intrinsics. Each
typed function must already have a runtime specialization. A typed function with
comptime parameters is eligible only when its static arguments are supported
integer/bool literals or captured scalar constants and the exact Futamura cache
key already exists with a registered target. A new static combination remains
eager because generating its projection is visible through `@has_fn`; this
reuses the existing Futamura cache, not a semantic analysis cache. At least one
non-comptime argument must be proven runtime; its supported scalar expression may use literals,
captured constants, the caller's parameters, known direct scalar calls and supported
intrinsic calls. An argument may contain already-specialized typed runtime
calls recursively, including grouped scalar expressions and short-circuit
operators. Each call must prove runtime independently: an eligible caller
parameter or a direct nested typed runtime call can prove its argument runtime
when passed through the audited operations below. At least one non-comptime
argument prevents ordinary pure-call CTFE. A grouped chain may also pass through `abs`, `clz`, `ctz`,
`pop_count`, `byte_swap`, `bit_reverse`, `likely`, `unlikely` or `black_box`.
The bounded proof also follows runtime values through scalar unary and binary
operators (including comparisons and short-circuit expressions), audited numeric,
overflow, division, clamp, float and already-created v10 scalar helpers. For `select`, a
runtime condition, two runtime branches, or a literal condition selecting a
runtime branch proves its result runtime; an unselected runtime branch does not.
`float_cast` and `bit_cast` can carry proof from their value operand for
unambiguous supported destination types, including nested typed calls.
`int_cast` and `truncate` can derive a comptime result from literal SIR, so
their proof accepts a direct runtime parameter or validated typed call, known
scalar function calls with a proven runtime argument, and runtime operands of
the audited numeric, overflow, division, float, multiply-high, `black_box`,
and already-created v10 generated-helper lowerings, and runtime unary/binary
operators. These create non-literal SIR. `select` is accepted only when its runtime condition constructs a Select,
or the selected branch (or both possible branches) independently proves a
non-literal SIR result. These forms may be grouped within the bounded proof;
other composed operands stay conservative. Explicitly grouped value arguments
of supported type queries may contain already-specialized typed calls, but the
query result itself does not prove runtime. The multi-argument proof handles multiple nested typed calls, each independently
validated, within the shared scan budget; ambiguous and more complex expressions
fall back. Other intrinsic-containing expressions do not provide that proof. Native codegen for
runtime `bit_reverse` is still unsupported at O0/O1 on x86-64 (E0902),
independently of lazy analysis. Known scalar calls, selected numeric intrinsics
and explicitly grouped supported type queries may surround the nested call;
other type queries, expression templates, unknown calls and first-use generated
helpers still fall back. The combined
scan is limited to 16 typed calls and to the real expansion-depth limit, counting
surrounding statement-template wrappers. Each call must ultimately derive its
runtime proof from a caller parameter; arbitrary intrinsics cannot be used as
proof because they may produce comptime values even from runtime inputs. The same restricted
expression is also supported in a bounded prefix of `let` initializers and in
a final `return` after that prefix, provided earlier locals cannot shadow captured bindings. Previous locals may be used in
supported initializers, but they do not prove that the typed call is runtime;
an independent parameter-dependent argument remains mandatory. Initializers
with user templates after previous locals remain eager to avoid hidden captures.
The remaining body must pass the ordinary scalar preflight. The condition of
the first `if` or `while` statement and the bounds of the first range `for`
can use the same restricted typed calls, including after the bounded `let`
prefix: those expressions are analyzed before branch refinement or introduction
of the loop variable. The same shadowing, template-capture and runtime-proof
restrictions apply. A bounded sequence of semicolon- or newline-separated expression
statements beginning with supported typed calls can likewise be deferred, and
may alternate with supported `let` bindings in the straight-line prefix. Later
initializers and calls see preceding locals, but those locals do not by themselves
prove a runtime argument. The prefix may end with a final supported typed return or the first supported
`if`/`while` condition or `for` bounds. Scanning stops before other statements,
assignments or control flow; the combined masked-expression limit remains 16.
Statement-template wrappers containing bounded straight-line sequences of
supported expressions with existing typed calls, nested supported wrappers,
known direct scalar calls, supported builtin intrinsic statements, and bare
nested blocks may also appear in that prefix.
Supported scalar-expression arguments retain
unparenthesized textual substitution, and unused arguments are not evaluated.
The same runtime proof, shadowing and hygiene-order restrictions apply; wrapper
assignments, control flow, recursive chains and excessive expansion work still
fall back. If typed-call runtime proof fails inside a wrapper expression, the
general expression scanner cannot accept that expression as a fallback: the
containing function stays eager. Tests also check first-use helper visibility
through wrappers for all 22 supported generated scalar helpers. Calls inside branches
or after preceding control flow remain eager, because an equality fact can make
an immutable runtime parameter compile-time constant. All-constant
calls, other typed calls after non-`let` statements and first specializations outside the direct-call case above remain eager. Nesting inside unsupported intrinsic or
template calls, and existing macro collisions for direct calls, also remain eager. This is not full intrinsic
support.
Self-recursion and mutual recursion through pure prototypes are supported.
Eligible call signatures have only plain `int`/`isize`/`usize`/`float`/`f32`/`f64`/`bool`/`str`/fixed-width
integer parameters and supported value or `void` return types, no contracts or comptime
parameters. Refined float signatures remain eager. Named scalar type bindings
in deferred signatures and supported local annotations are
preserved against later struct declarations and the generic type environment of
the eventual caller. Call names that were
bound to functions remain function calls even if an expression or statement
macro with the same name is introduced later. A call whose name already belongs
to either kind of macro stays eager: statement macros take precedence over
functions in statement position. Referenced supported constants are captured at
function definition time and do not change when later constants are redefined
or when the function is called from a generic context. Local bindings may be
mutable for `let` and optionally annotated `int`, `isize`, `usize`, `float`,
`f32`, `f64`, `bool`, `str`, or a fixed-width integer. Local `const` initializers
are still required to be compile-time values when analyzed. Supported initializers
may span lines inside parentheses;
at top level they must end with a semicolon, a closing brace, or an unambiguous
newline before the next statement, including scalar literal and supported
intrinsic expression statements. A nested block can follow a newline-terminated
initializer unless its last token is a bare identifier: that ambiguous case
stays eager because a later struct can change parsing. Operators on a new line
are not treated as statement starts; other multiline initializers stay eager. Binary bitwise `&` and `&=`
are supported; unary `&` borrows remain eager. Local names are tracked by
scope and become visible only after their initializer. Supported `for` loops
use scalar ranges (`..` or `..=`), including the supported scalar intrinsics in
the bounds; the induction variable is bound only inside the loop body, never in
the range bounds. Functions are analyzed
when called, introspected (including `@max_stack_bytes`), used by `@bake_table`,
or selected for a Futamura projection. Explicit purity and effect checks are performed at that point.
An unused function in this subset is omitted from SIR. `main` is always
analyzed. Test-mode functions remain eager.

The frontend still lexes these bodies and checks declarations, signatures,
duplicate definitions and missing definitions. A previously referenced
prototype forces its eventual definition to be analyzed. Mismatched or unclosed
parentheses and braces, missing `for` range bounds, and certain missing
operands or conditions force the ordinary parser to report the error even for
unused functions. A separate, bounded syntax-only body recognizer now checks
nested blocks and the supported `let`, `const`, `if`/`else`, `while`, `for`,
`return`, `break`, `continue`, expression and assignment statements before
deferral. Simple statements must have the same terminator (semicolon, newline,
comma, closing brace or end of input) required by the ordinary parser. It does
not resolve names or check types, mutability, or effects.
Unrecognized syntax falls back to the ordinary parser. The recognizer does not
cover the full Golda grammar, and is followed by the existing conservative
binding/eligibility scan; it is not a general syntax-only frontend. Source positions are preserved by
retaining a shared immutable lexer source and its cursor, not by reconstructing
a fragment with new offsets.

This is deliberately **not general lazy analysis**. Bodies with unsupported
calls (including expression macros, unknown functions and non-pure prototypes
without definitions), unsupported global names, other local declarations, unsupported
control flow, contracts, resource types, compile-time parameters or non-plain
signatures still follow the eager path. A name immediately followed by `{` also
stays eager because a later struct declaration can change its interpretation.
Generic and generated functions keep their existing behavior. Golda does not
currently have a `pub` modifier. Fully lazy ordinary functions require a safe
representation of definition-time name/constant environments, recursive call
and effect handling, generated-source lifetimes, and a policy for syntax
validation of unreachable code.

The experimental inter-compilation semantic cache and expression-body cache
have been removed. Existing generic-specialization reuse and the pre-existing
optimizer cache are separate compiler mechanisms.

The lazy integration tests compare selected shadowing and compile-time intrinsic
cases against test mode, which disables ordinary-function deferral. They compare
reference-evaluated results or diagnostic codes and source spans. This is a small
regression corpus, not a full differential test of the language.

## Typed-call intrinsic audit boundaries

The typed-call proof is not a blanket classification of the intrinsic catalog:

- Numeric and selected bit/float operations have runtime proof only for the
  audited lowerings described above. The 22 v10 scalar helper calls require an
  already materialized, eligible helper; first use stays eager. Both runtime
  multiply-high operations create `StdCall` without a generated helper.
- Type/layout queries return comptime results even when they inspect a runtime
  expression. Explicit grouping permits a checked nested typed call, but never
  makes the query a runtime proof. Untested query forms fall back.
- Compile-time evaluation, hashes, formatting and diagnostics may fold, fail,
  read files, or depend on source context; only separately recognized forms are
  eligible and none are treated as a generic runtime-value proof.
- Regex/perfect-hash helpers, first Futamura projections and typed first
  specializations have observable creation order and names. Their unsupported
  first-use forms stay eager rather than being silently reordered.
- Aggregate/type constructors, structural reflection, arbitrary templates and
  call-graph or machine-code introspection require separate context and SIR
  audits; the typed scanner does not claim general support for these categories.

## Remaining work toward general ordinary-function laziness

The current whitelist is an incremental implementation, not an estimate of
completion. The main remaining milestones are:

1. Extend the initial syntax-only body recognizer to the full Golda grammar and
   integrate it independently of semantic lowering, so malformed unused functions
   still report syntax errors without type-checking their bodies.
2. Preserve definition-time resolution for all supported names, imports,
   macros, types, constants, and generated-source contexts, rather than adding
   individual whitelist cases. Account for side effects and declaration order.
3. Extend on-demand materialization to the remaining signatures and bodies:
   ordinary prototypes with inferred purity, methods, structs and aggregates,
   references and resource/ownership checks, contracts, effects, and async/IRQ
   functions. Establish which must remain eager to preserve required guarantees.
4. Audit every consumer that constructs or inspects SIR directly, including
   compile-time evaluation, generated functions, introspection, and projection,
   so it requests the needed bodies and handles recursion and failures safely.
5. Add differential and end-to-end tests for each feature, target, optimization
   tier and error path; measure actual compilation performance and memory, not
   just token microbenchmarks. Resolve or separately track existing suite failures.

There is no `pub` syntax in the current language. If exports are introduced,
their bodies must be treated as roots of materialization. A reliable completion
estimate requires scoping the syntax/environment refactor and its regressions;
adding more whitelist entries alone cannot establish general completeness.

### Frontend scan microbenchmark

`cargo run --release --example lazy_analysis_bench -- unused` (or `called`)
constructs 400 synthetic scalar functions and times fresh, unoptimized frontend
compilation after one warmup. On this workspace, three alternating runs of the
previous duplicated checks versus the deduplicated body pass produced per-run
medians of 1.194–1.208 ms versus 1.113–1.151 ms for unused functions, and
4.070–4.123 ms versus 3.980–4.100 ms when all are called. Each run contains
seven samples. This compares only the scan-deduplication change, not general lazy
versus eager compilation; it is a small synthetic workload, not an end-to-end
or application performance claim. Remaining conservative checks still exist.

After adding typed-runtime preflight, a guard was added to skip it when no typed
runtime specialization exists, and speculative initializer parsing is skipped
when no typed intrinsic occurs. For the same benchmark without typed `@fn`, three
alternating runs before/after the guard measured 1.747–1.769 / 1.224–1.234 ms
unused and 4.536–4.612 / 3.963–4.106 ms called. These seven-sample medians
measure this guard against the immediately preceding implementation, not against
an eager compiler or a real project.

### Existing native loop-bound failure found during testing

A Linux x86-64 example whose `for` bounds each call a typed `@fn` with an
impure ordinary call as argument previously printed both expected values then
terminated with SIGSEGV at O1–O3, while O0 worked. The same behavior was
reproduced on base commit `51cb522`, and with eager frontend parsing. The cause
was a saved dynamic range bound left on the stack when a loop returned or made
a tail call. The x86-64 backend now unwinds active dynamic bounds on those
paths, including CFG returns. Tests cover nested loops, break/continue,
recursive and SIR tail returns on Linux and Windows/Wine; the original native
example runs at O0–O3 on both. This does not prove other backend paths safe.

### Existing optimization-tier difference in argument effects

For a call to `@pack_u16_le(@work(x), effect(x + 1))`, where both argument
calls print, x86-64 O0/O1 print the second argument first while O2/O3 print the
first argument first. This difference also reproduces in eager parsing and on
base commit `51cb522`; the O2/O3 inliner hoists the two calls in a different
order. The lazy/eager native regression compares the two modes separately at
each tier. This pre-existing optimizer inconsistency has not been fixed here.

### Typed nested diagnostics and depth checks (steps 9–10)

Differential tests cover malformed nested scalar intrinsics and argument counts,
plus delayed semantic errors and source spans after materialization, for Linux
and Windows targets. A nested typed-call/cast/generated-helper/numeric expression
is deferred at depth 4; at depth 17 conservative fallback preserves the eager
`E0801` diagnostic and span on both targets. The same depth-17 case originally
exhausted a standard test thread's stack in eager parsing before reaching the
guard. Smaller parser frames on the intrinsic path allow this case to reach the
existing guard without changing its limit. This is not a proof of bounded stack
use for arbitrary syntax or imported/generated source provenance.

The selected Linux suites pass (53 unit, 8 declaration, 12 dependent type,
10 generic cache, 684 lazy scalar, 3 lexer, and 42 native loop/effect tests).
The selected Windows/Wine suites pass (4 declaration, 10 generic cache, 649 lazy
scalar, 3 lexer, and 42 native loop/effect tests). Native differential cases
compare lazy and eager independently at O0–O3, not effects across tiers. The
compiler suite remains at 133/139, with the same six failures previously
reproduced on base commit `51cb522`. These selected tests do not establish full
lazy intrinsic or typed-`@fn` coverage; unsupported cases remain eager.

### Reflection extensions

`@variant_name_at` and `@variant_arity` may be deferred when the enum or ADT
is already defined and the selector is a bounded, literal-only scalar expression.
The resolved type is captured to prevent a generic caller's type parameter from
changing it. `@is_futamura_specialized` may be deferred for an already-defined
function; unknown or forward names remain eager because a later specialization
can change the answer. Reflection selector expressions composed only of scalar
literals and operators are also accepted for `@has_field`, `@field_offset`,
`@field_name`, `@field_type_name`, `@has_variant`, and `@enum_name`. Names,
calls, malformed syntax, and longer selectors use the eager path. Expression
templates and eligible type-query expressions use the same restrictions.

The six other intrinsics above already had narrower lazy support and now accept
additional selector expressions. Additional bounded cases are described below;
the intrinsic catalog as a whole is not yet covered.

### Twelve additional intrinsic forms

The following seven type constructors can be deferred in eligible type queries
and scalar cast destinations: `@IntFitting`, `@UnsignedInt`, `@SignedInt`,
`@TypeOf`, `@ElemType`, `@FieldType` and `@SelectType`. The recognizer is bounded
to 16 type levels and literal-only value expressions, simple primitive/named
existing types, and literal array lengths. It captures previously declared
struct/enum/width type bindings. Richer expressions, generic constructors,
unknown or ambiguous types, unsupported syntax, and excessive nesting fall
back to the ordinary parser. Successful syntax recognition is not semantic
validation; semantic errors are reported when a deferred body is materialized.

Five value intrinsics have additional bounded lazy cases: `@splat` with scalar
arguments; `@bake_table` with a literal length and an already-materialized
pure generator whose entire SIR is one call-free arithmetic return;
`@variant_tag` of a previously defined simple enum variant; `@field_get` from a
zero-argument, already-defined struct-returning ordinary function with a literal
selector; and `@implements` on a primitive type with a bare trait name, provided
the earlier implementation set contains no generic implementation blocks.
The latter snapshots implementation blocks at declaration time and uses that
snapshot only for the trait query. Later implementations cannot change the
answer. Other shapes remain eager; in particular these rules do not claim full
aggregate, user-type, trait-bound, CTFE, or type-constructor support.

Together with the three earlier reflection cases, this is 15 newly deferred
intrinsic names for these documented forms, not complete lazy coverage for all
forms of these names. Differential tests compare bodies/diagnostics and the
trait snapshot; tests compile all twelve forms at O0–O3 for Linux and Windows,
and execute a combined program and compare field-access effects natively on
both targets (Windows through Wine). More complex signature, template, imported
source and generated-code contexts still need independent coverage.

Final selected regression run after this group: Linux 53 unit, 8 declaration,
12 dependent-type, 10 generic-cache, 699 lazy-scalar, 3 lexer, and 45 native
loop/effect tests; Windows/Wine 4 declaration, 10 generic-cache, 664
lazy-scalar, 3 lexer, and 45 native loop/effect tests. The separate compiler
suite remains at 133/139, with the same six previously reproduced baseline
failures. These numbers describe the selected runs, not the entire repository.

### Plain aggregates and selected prelude calls

Eligible ordinary functions can also defer simple scalar-field struct parameters
and returns, scalar array parameters, local array literals/repeats, and plain
struct construction, field access and indexing. Named types are captured at the
function definition; arrays cannot yet be returned lazily. Struct construction
is restricted to the same plain types as signatures, rather than recursively
assuming that resource-containing aggregates are safe. Unsupported forms retain
the eager path. This does not establish general aggregate or ownership support.

A selected whitelist of ordinary prelude calls (printing, basic numeric and
string queries, assertions and black-boxing) is deferred only for recognized
source arities and eligible argument syntax. The prelude binding is captured at
the declaration so a subsequent ordinary function with the same name does not
change it. Unlisted calls, including scheduler operations, remain eager; the
restricted buffer cases described below are also supported. Qualified native
`std.module.function(...)` and `std::module::function(...)` calls are deferred
for a separate whitelist of numeric and string operations, including calls in
eligible expression templates. Their arity is checked before deferral; unknown
or catalog-backed members and resource operations still fall back to eager
analysis. This is not complete standard-library, intrinsic, or language coverage;
semantic errors in otherwise eligible unused bodies are delayed until use.

### Contracted functions, local annotations, and simple async bodies

Standalone non-`pure` functions can defer bodies with `requires` and `ensures`
clauses that refer only to parameters, `result`, literals and scalar operators.
The clauses and their types are checked at declaration; call preconditions and
body postconditions are checked when the body/call is analyzed. An invalid
postcondition in an unused eligible function is therefore reported later. To
preserve existing declaration guarantees, explicitly pure functions and
prototype-completing definitions with contracts remain eager. Contracts with
external names or calls also stay eager. Eligible callers of previously declared
contracted functions can be deferred; their call-site proofs are not skipped.

Local annotations can name supported plain structs and arrays with literal
lengths; index expressions can contain supported scalar operations, known calls,
and nested local accesses, subject to the usual bounded syntax and binding
capture. Primitive-looking names shadowed by a struct remain eager. Resource and
generic aggregates are not covered.

Simple `async fn` bodies with eligible signatures and syntax can be deferred;
the async flag is preserved during materialization and future creation/await
semantics are unchanged on tested cases. Eligible calls to previously declared
simple async functions and `.await` on local futures or call results can also be
deferred; unsupported syntax and resource-bearing async signatures stay eager. CTFE await was tested for Linux and Windows
at O0–O3; runtime-effectful await was tested on Linux. Windows runtime await for
the effectful test reaches the pre-existing missing `__rt_sched_value` backend
helper, reproduced at the base revision. IRQ-safe functions remain eager.

Previously declared plain enums can be used as deferred parameter/return types,
and known payload-free `Enum::Variant` values can appear in eligible bodies.
The enum type binding is captured at declaration. Payload ADTs, generic enum
instances and associated methods are not covered by this rule.


### Linear buffers, borrows and composed async calls

For eligible ordinary functions, `OwnedBuf` parameters/returns and locally
annotated values, selected buffer operations (including transactional resize),
scalar shared references and scalar-element slices can be deferred. Direct
local `&x` and `&mut x` borrows, dereferences, and supported slice parameters,
returns and calls are captured without performing ownership transitions during
preflight. The regular parser and mandatory SIR verifier still enforce move,
leak, borrow, mutability, lifetime, and effect obligations when the function is
materialized and before the program is accepted. Thus an error in an unused
eligible body can appear only when the body is used. Slice-returning bodies are
currently limited to returning a slice parameter directly, so the existing
immediate E0704 local-slice escape diagnostic is preserved. Definitions
completing a reference-returning prototype stay eager, as do unsupported
aggregate/resource shapes; this does not establish general ownership or device/DMA/IRQ support.
Direct resource operations in explicitly `pure fn` stay eager to preserve the
existing resource effect seal. Definition-time prelude binding is retained even
if a later user function has the same spelling.

Previously declared simple async functions can call one another and await their
local futures or direct results; those futures remain linear and are checked on
materialization. Async signatures containing resources or borrowed values and
unsupported future operations remain eager. Native runtime-effectful await is
only exercised on Linux because the baseline Windows backend lacks the required
scheduler helper; CTFE-only await is cross-compiled for both targets.

Braced and semicolon/newline-terminated unbraced `defer` bodies composed of
eligible statements can also be deferred. The normal parser performs its
existing dry-run type/ownership checks and emits cleanups on materialization;
LIFO order and buffer cleanup are tested natively. Diagnostics inside captured
defer source are rebased to their enclosing source position, including through
outer expansions. Nested defer and control-flow exits inside a defer block remain
eager, as do `errdefer` forms not recognized by this preflight.

### Additional local metadata and existing Futamura projections

`@field_get(local, literal)` and `@variant_tag(local)` can be deferred when
`local` is an in-scope binding; the ordinary parser performs all type, field and
ownership checks on materialization. These forms also work with parameters of
eligible expression templates. `@embed_bytes`, `@splat` and `@static_str_map`
can occur in eligible expression templates and value-type queries. File reads
are deliberately postponed, as for `@embed_str`: a missing or changed file may
therefore produce a different result or error than eager definition-time CTFE.

`@futamura_opcodes` can be deferred for a previously defined interpreter or an
already existing compiler handle; constant-name resolution is snapshotted.
Unknown handles remain eager because a compiler may appear later.
`@futamura_1` and `@specialize` can be deferred for an already materialized
first-projection cache entry with a literal first static argument and simple
dynamic arguments. The same restricted reuse works for `@futamura_compile`
when its second-projection target already exists, while capturing the compiler
handle binding. An initial specialization remains eager, since the generated
function is observable by `@has_fn` and generation order.

`@futamura_2`, `@futamura_3`, `@cogen_compiler`, and `@cogen_compile` can
now occur in eligible deferred bodies and expression templates, including
supported value-type queries. The scanner handles already-defined and named
generated interpreters, captured or local cogen handles, nested `@futamura_3()`,
scalar expressions, selected calls and aggregate-valued intrinsics, nested
projections/templates, nested array/repeat and simple struct literals, and captured
aggregate constants, including indexed constants and `&PROG`. The cogen call's
trailing comma is accepted. Nested
projection and aggregate preflight uses a shared 16-level re-entry guard. It does not support every
expression or context, excessive depth, or ambiguous binding; those cases
retain eager fallback. A previously instantiated pure scalar generic function
can now be called with explicit builtin type and literal integer/bool const
arguments, including inside a projection argument. An already-instantiated
one-parameter identity-shaped generic signature can also use inference from a
single scalar literal. Its exact existing generated symbol is bound at the
ordinary function's declaration, and replacing a comptime generic first
materializes its earlier deferred users. This does not make a first generic
instantiation, general inferred generic calls, bounded type parameters,
nonliteral const generic arguments, or arbitrary generic bodies lazy. The ordinary projection parser itself expects an
already-resolved interpreter name rather than generic instantiation syntax. The compiler records potentially generating
bodies, then materializes earlier bodies in declaration order when a later
Futamura operation or generated-function observer requires that state. This
preserves tested handle and residual-name order, at the cost of materializing an
otherwise unused earlier body. It is not unconditional laziness or a proof for
all possible compiler interactions.
