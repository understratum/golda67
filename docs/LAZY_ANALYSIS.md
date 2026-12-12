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
also support deferred bodies. Embedded files are read when the function is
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
supported primitive and scalar width annotations. Bounded `if`/`else`, `while`,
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
and its name is visible to `@has_fn`. One narrow exception is an ordinary scalar
function whose entire body is a supported scalar return expression containing
up to 16 `@typed(arguments)` calls, including grouping parentheses or nesting
inside known ordinary scalar calls and selected scalar numeric intrinsics. Each
typed function must already have a runtime specialization and have only non-comptime
parameters; each argument must be a supported scalar expression over literals,
captured constants, the caller's parameters, known direct scalar calls and supported
intrinsic calls. At least one argument of each call must use a caller parameter without involving intrinsics,
which may produce comptime values even from runtime inputs. The same restricted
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
restrictions apply. A first expression statement beginning with a supported typed
call can likewise be deferred after that prefix; statements following it are not
scanned for additional typed calls. Calls inside branches
or after preceding control flow remain eager, because an equality fact can make
an immutable runtime parameter compile-time constant. All-constant
calls, other typed calls after non-`let` statements and first specializations remain eager. Nesting inside unsupported intrinsic or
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
