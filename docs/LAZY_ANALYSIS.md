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
nested materialization. Simple type and layout queries such as
`@size_of(u8)`, `@is_float(f32)`, and `@type_eq(int, bool)` are also deferred
with explicit supported primitive types, local values, literals, or parenthesized
previously defined scalar/string constants, including bare globals when their
value binding is unambiguous at definition. Simple unary `-`, `not`, and `~`
expressions over those values are supported. Named primitive, constant, and
value-versus-type bindings are captured against later shadowing. `@interval_lo`
and `@interval_hi` also accept these simple values. More complex expressions
and user types stay eager for these queries. These supported queries may also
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
Inside supported templates, type queries accept builtin type keywords, scalar
literals, expression-template parameters, local values, scalar constants and
unambiguous named scalar width types, including simple parenthesized or unary
value expressions; scalar casts accept builtin and unambiguous named scalar
destinations. The bindings and value-versus-type resolution are
captured before later shadowing. User-defined types
and richer type-query forms still fall back to eager analysis. Declaration queries use
the caller function's definition-time context, including through nested
`@fn` expansions. `@has_fn` also sees helpers created earlier while materializing
the same body, while hiding unrelated later declarations. A query for an internal
regex or perfect-hash helper name materializes earlier deferred bodies that may
generate such helpers, in declaration order; this can surface their diagnostics.
Bodies without such a generator are not forced by that query. `@embed_str` reads
its file at materialization, and compile-time
assertions/errors in an unused deferred function are not executed. Free names
are bound at the template's call site, not its declaration or an outer template's
parameters. Statement `@fn` templates can also be deferred for a bounded
sequence of assignments to existing locals with supported scalar right-hand
sides. Scalar expression arguments use the language's unparenthesized textual
substitution rules; unused arguments are not evaluated. Bindings and declaration-
query context in that expansion are captured at the caller; declarations, nested
blocks and other complex statement templates remain eager. Recursion, excessive nesting or scanning work, unknown names, richer
nested intrinsics and typed `@fn` also fall back to eager analysis. In
particular, a typed `@fn` runtime specialization is created at its first call,
can capture then-current constants, and its generated name is visible to
`@has_fn`. Skipping an earlier unused caller could change both that binding and
subsequent declaration queries, so deferring typed calls requires preserving
those effects rather than merely postponing the call. This is not full intrinsic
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
