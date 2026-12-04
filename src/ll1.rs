use std::collections::{BTreeMap, BTreeSet};

/// Formal LL(1) Context-Free Grammar representation and static Parse-Table Verifier for Golda.
///
/// Key design choices that make Golda strictly LL(1) (`k = 1` token lookahead, 0 backtracking):
/// 1. Top-level items have pairwise disjoint `FIRST` tokens (`import`, `struct`, `enum`,
///    `const`, `comptime`, `macro`, `pure`, `fn`, `@intrinsic`), with `comptime` left-factored
///    into `ComptimeTail -> '{' ... | 'fn' ... | Ident ...`.
/// 2. Statements have pairwise disjoint `FIRST` tokens (`let`, `return`, `if`, `match`, `while`,
///    `for`, `par_for`, `break`, `continue`, `comptime`, '{', ';') plus expression/assignment
///    statements left-factored as `ExprStmt -> Expr AssignTail`.
/// 3. Struct literals use explicit prefix `new StructName { ... }` or left-factored `Ident :: { ... }`
///    rather than bare `Ident { ... }`, ensuring `'{'` is NEVER in the tail of `Expr` and eliminating
///    the classic Rust/Go `if expr { ... }` `FIRST`/`FOLLOW` conflict!
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sym {
    Term(&'static str),
    NonTerm(&'static str),
}

#[derive(Debug, Clone)]
pub struct Production {
    pub lhs: &'static str,
    pub rhs: Vec<Sym>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ll1Conflict {
    pub non_term: &'static str,
    pub lookahead: &'static str,
    pub prod_a: usize,
    pub prod_b: usize,
}

#[derive(Debug, Clone)]
pub struct Ll1Report {
    pub non_terminals: usize,
    pub productions: usize,
    pub table_entries: usize,
    pub conflicts: Vec<Ll1Conflict>,
}

pub fn golda_ll1_productions() -> Vec<Production> {
    use Sym::{NonTerm as N, Term as T};
    let rule = |lhs: &'static str, rhs: Vec<Sym>| Production { lhs, rhs };

    vec![
        // Program -> TopList EOF
        rule("Program", vec![N("TopList"), T("EOF")]),
        rule("TopList", vec![N("TopItem"), N("TopList")]),
        rule("TopList", vec![]),

        // TopItem (pairwise disjoint FIRST sets; non-block items end with lexical StmtEnd `;`/newline!)
        rule("TopItem", vec![T("dependent"),T("Ident"),T(":"),N("DepTerm"),T("="),N("DepTerm"),T("StmtEnd")]),
        rule("DepTerm",vec![T("Ident"),N("DepSuffix")]),
        rule("DepTerm",vec![T("IntLit")]),
        rule("DepSuffix",vec![T("["),T("Ident"),T(":"),N("DepTerm"),T("]"),N("DepTerm")]),
        rule("DepSuffix",vec![T("("),N("DepTerm"),N("DepArgsTail"),T(")")]),
        rule("DepSuffix",vec![]),
        rule("DepArgsTail",vec![T(","),N("DepTerm"),N("DepArgsTail")]),
        rule("DepArgsTail",vec![]),
        rule("TopItem", vec![T("import"), N("ModulePath"), T("StmtEnd")]),
        rule("TopItem", vec![T("struct"), T("Ident"), N("TypeParamsOpt"), T("{"), N("FieldDeclList"), T("}")]),
        rule("TopItem", vec![T("enum"), T("Ident"), N("TypeParamsOpt"), T("{"), N("VariantList"), T("}")]),
        rule("TopItem", vec![T("const"), T("Ident"), N("OptTypeAnnot"), T("="), N("Expr"), T("StmtEnd")]),
        rule("TopItem", vec![T("comptime"), N("TopComptimeTail")]),
        rule("TopItem", vec![T("macro"), T("Ident"), T("("), N("IdentListOpt"), T(")"), N("MacroBody")]),
        rule("TopItem", vec![T("device"), T("Ident"), T("@"), T("IntLit"), T(".."), T("IntLit"), T("{"), N("RegDeclList"), T("}")]),
        rule("TopItem", vec![T("irq_safe"), N("IrqFnTail")]),
        rule("TopItem", vec![T("pure"), T("fn"), N("FnRest")]),
        rule("TopItem", vec![T("fn"), N("FnRest")]),
        rule("TopItem", vec![T("trait"), T("Ident"), N("TypeParamsOpt"), T("{"), N("TraitItemList"), T("}")]),
        rule("TopItem", vec![T("impl"), N("TypeParamsOpt"), N("ImplHeadType"), N("ImplForOpt"), T("{"), N("ImplItemList"), T("}")]),
        rule("TopItem", vec![T("test"), N("TestNameOpt"), N("Block")]),
        rule("TopItem", vec![T("@intrinsic"), N("TopIntrinsicTail")]),

        rule("TopIntrinsicTail", vec![T("("), N("IntrinsicPayload"), T(")"), T("StmtEnd")]),
        rule("TopIntrinsicTail", vec![T("Ident"), N("TypeParamsOpt"), T("("), N("ParamListOpt"), T(")"), N("UserAtFnRest")]),
        rule("UserAtFnRest", vec![T("=>"), N("Expr"), T("StmtEnd")]),
        rule("UserAtFnRest", vec![N("RetTypeOpt"), N("ContractList"), N("Block")]),

        rule("TraitItemList", vec![N("TraitItem"), N("TraitItemList")]),
        rule("TraitItemList", vec![]),
        rule("TraitItem", vec![T("pure"), T("fn"), N("TraitFnRest")]),
        rule("TraitItem", vec![T("fn"), N("TraitFnRest")]),
        rule("TraitFnRest", vec![T("Ident"), N("TypeParamsOpt"), T("("), N("ParamListOpt"), T(")"), N("RetTypeOpt"), N("ContractList"), N("TraitFnEnd")]),
        rule("TraitFnEnd", vec![N("Block")]),
        rule("TraitFnEnd", vec![T("StmtEnd")]),
        rule("TraitFnEnd", vec![]),

        rule("ImplHeadType", vec![T("Ident"), N("TypeQualTail"), N("TypeArgsOpt")]),
        rule("ImplHeadType", vec![T("int"), N("IntRefineOpt")]),
        rule("ImplHeadType", vec![T("float")]),
        rule("ImplHeadType", vec![T("bool")]),
        rule("ImplHeadType", vec![T("str")]),
        rule("ImplHeadType", vec![T("&"), N("SliceTypeRest")]),

        rule("ImplForOpt", vec![T("for"), N("Type")]),
        rule("ImplForOpt", vec![]),

        rule("ImplItemList", vec![N("ImplItem"), N("ImplItemList")]),
        rule("ImplItemList", vec![]),
        rule("ImplItem", vec![T("comptime"), T("fn"), N("FnRest")]),
        rule("ImplItem", vec![T("irq_safe"), N("IrqFnTail")]),
        rule("ImplItem", vec![T("pure"), T("fn"), N("FnRest")]),
        rule("ImplItem", vec![T("fn"), N("FnRest")]),

        rule("TestNameOpt", vec![T("StrLit")]),
        rule("TestNameOpt", vec![T("Ident")]),
        rule("TestNameOpt", vec![]),

        rule("IrqFnTail", vec![T("pure"), T("fn"), N("FnRest")]),
        rule("IrqFnTail", vec![T("fn"), N("FnRest")]),

        rule("RegDeclList", vec![T("Ident"), T("Ident"), T("@"), T("IntLit"), T(":"), T("Ident"), N("Type"), N("RegMaskOpt"), N("RegDeclSep"), N("RegDeclList")]),
        rule("RegDeclList", vec![]),
        rule("RegMaskOpt", vec![T("&"), T("IntLit")]),
        rule("RegMaskOpt", vec![]),
        rule("RegDeclSep", vec![T(",")]),
        rule("RegDeclSep", vec![T("StmtEnd")]),
        rule("RegDeclSep", vec![]),

        // Left-factored `comptime` at top-level (`comptime { ... }`, `comptime fn f(...) { ... }`, `comptime fn @f(...) { ... }`, `comptime fn f = @futamura_1(...)`, `comptime c = @futamura_2(...)`)
        rule("TopComptimeTail", vec![T("{"), N("StmtList"), T("}")]),
        rule("TopComptimeTail", vec![T("fn"), N("FnOrAtIdent"), N("TopComptimeFnTail")]),
        rule("TopComptimeTail", vec![T("const"), T("Ident"), N("OptTypeAnnot"), T("="), N("Expr"), T("StmtEnd")]),
        rule("TopComptimeTail", vec![T("Ident"), N("OptTypeAnnot"), T("="), N("Expr"), T("StmtEnd")]),

        rule("FnOrAtIdent", vec![T("Ident")]),
        rule("FnOrAtIdent", vec![T("@intrinsic")]),

        rule("TopComptimeFnTail", vec![N("TypeParamsOpt"), T("("), N("ParamListOpt"), T(")"), N("UserAtFnRest")]),
        rule("TopComptimeFnTail", vec![T("="), N("Expr"), T("StmtEnd")]),

        rule("ModulePath", vec![T("Ident"), N("ModulePathTail")]),
        rule("ModulePathTail", vec![T("."), N("ModuleStep"), N("ModulePathTail")]),
        rule("ModulePathTail", vec![]),
        rule("ModuleStep", vec![T("Ident")]),
        rule("ModuleStep", vec![T("test")]),
        rule("ModuleStep", vec![T("*")]),

        rule("MacroBody", vec![T("{"), N("StmtList"), T("}")]),
        rule("MacroBody", vec![T("=>"), N("Expr"), T("StmtEnd")]),

        rule("FnRest", vec![T("Ident"), N("TypeParamsOpt"), T("("), N("ParamListOpt"), T(")"), N("RetTypeOpt"), N("ContractList"), N("Block")]),
        rule("TypeParamsOpt", vec![T("["), N("TypeParamList"), T("]")]),
        rule("TypeParamsOpt", vec![]),
        rule("TypeParamList", vec![N("TypeParam"), N("TypeParamTail")]),
        rule("TypeParamTail", vec![T(","), N("TypeParam"), N("TypeParamTail")]),
        rule("TypeParamTail", vec![]),
        rule("TypeParam", vec![T("const"), T("Ident"), T(":"), N("Type")]),
        rule("TypeParam", vec![T("Ident"), N("TraitBoundsOpt")]),
        rule("TraitBoundsOpt", vec![T(":"), N("TraitBoundList")]),
        rule("TraitBoundsOpt", vec![]),
        rule("TraitBoundList", vec![T("Ident"), N("TypeArgsOpt"), N("TraitBoundTail")]),
        rule("TraitBoundTail", vec![T("+"), T("Ident"), N("TypeArgsOpt"), N("TraitBoundTail")]),
        rule("TraitBoundTail", vec![]),
        rule("RetTypeOpt", vec![T("->"), N("Type")]),
        rule("RetTypeOpt", vec![]),
        rule("ContractList", vec![T("requires"), N("Expr"), N("ContractList")]),
        rule("ContractList", vec![T("ensures"), N("Expr"), N("ContractList")]),
        rule("ContractList", vec![]),

        rule("ParamListOpt", vec![N("Param"), N("ParamListTail")]),
        rule("ParamListOpt", vec![]),
        rule("ParamListTail", vec![T(","), N("Param"), N("ParamListTail")]),
        rule("ParamListTail", vec![]),
        rule("Param", vec![T("comptime"), T("Ident"), T(":"), N("Type")]),
        rule("Param", vec![T("Ident"), N("ParamTypeOpt")]),
        rule("ParamTypeOpt", vec![T(":"), N("Type")]),
        rule("ParamTypeOpt", vec![]),

        rule("FieldDeclList", vec![T("Ident"), T(":"), N("Type"), N("FieldDeclTail")]),
        rule("FieldDeclList", vec![]),
        rule("FieldDeclTail", vec![T(","), N("FieldDeclList")]),
        rule("FieldDeclTail", vec![]),

        rule("VariantList", vec![T("Ident"), N("VariantValOpt"), N("VariantTail")]),
        rule("VariantList", vec![]),
        rule("VariantValOpt", vec![T("="), T("IntLit")]),
        rule("VariantValOpt", vec![T("("), N("TypeListOpt"), T(")")]),
        rule("VariantValOpt", vec![]),
        rule("TypeListOpt", vec![N("Type"), N("TypeListTail")]),
        rule("TypeListOpt", vec![]),
        rule("TypeListTail", vec![T(","), N("TypeListOpt")]),
        rule("TypeListTail", vec![]),
        rule("VariantTail", vec![T(","), N("VariantList")]),
        rule("VariantTail", vec![]),

        rule("IdentListOpt", vec![T("Ident"), N("IdentListTail")]),
        rule("IdentListOpt", vec![]),
        rule("IdentListTail", vec![T(","), T("Ident"), N("IdentListTail")]),
        rule("IdentListTail", vec![]),

        // Types (`int`, `int[lo..hi]`, `float`, `bool`, `str`, `void`, `OwnedBuf`, `i64x4`, `f64x4`, `[T; N]`, `&[T]`, `&mut [T]`, `Ident` incl. `i1..i64` / `u1..u64` / `f32` / `f64`)
        rule("Type", vec![T("int"), N("IntRefineOpt")]),
        rule("Type", vec![T("float")]),
        rule("Type", vec![T("bool")]),
        rule("Type", vec![T("str")]),
        rule("Type", vec![T("void")]),
        rule("Type", vec![T("OwnedBuf")]),
        rule("Type", vec![T("DmaBuf")]),
        rule("Type", vec![T("DmaInFlight")]),
        rule("Type", vec![T("i64x4")]),
        rule("Type", vec![T("f64x4")]),
        rule("Type", vec![T("["), N("Type"), T(";"), N("Expr"), T("]")]),
        rule("Type", vec![T("&"), N("SliceTypeRest")]),
        rule("Type", vec![T("@intrinsic"), T("("), N("IntrinsicPayload"), T(")")]),
        rule("Type", vec![T("Ident"), N("TypeQualTail"), N("TypeArgsOpt")]),
        rule("TypeQualTail", vec![T("."), T("Ident"), N("TypeQualTail")]),
        rule("TypeQualTail", vec![]),
        rule("TypeArgsOpt", vec![T("["), N("TypeArgList"), T("]")]),
        rule("TypeArgsOpt", vec![]),
        rule("TypeArgList", vec![N("TypeArg"), N("TypeArgTail")]),
        rule("TypeArgTail", vec![T(","), N("TypeArgList")]),
        rule("TypeArgTail", vec![]),
        rule("TypeArg", vec![N("Type")]),
        rule("TypeArg", vec![T("IntLit")]),
        rule("TypeArg", vec![T("-"), T("IntLit")]),

        rule("SliceTypeRest",vec![T("int"),N("IntRefineOpt")]),
        rule("SliceTypeRest",vec![T("float")]),
        rule("SliceTypeRest",vec![T("bool")]),
        rule("SliceTypeRest",vec![T("Ident"),N("TypeQualTail"),N("TypeArgsOpt")]),
        rule("SliceTypeRest", vec![T("mut"), T("["), N("Type"), T("]")]),
        rule("SliceTypeRest", vec![T("["), N("Type"), T("]")]),

        rule("IntRefineOpt", vec![T("["), N("BoundLit"), T(".."), N("BoundLit"), T("]")]),
        rule("IntRefineOpt", vec![]),
        rule("BoundLit", vec![T("IntLit")]),
        rule("BoundLit", vec![T("-"), T("IntLit")]),
        rule("BoundLit", vec![T("Ident")]),

        rule("OptTypeAnnot", vec![T(":"), N("Type")]),
        rule("OptTypeAnnot", vec![]),

        // Blocks & Statements (strictly LL(1) with Go-style lexical `StmtEnd` `;` / newline ASI!)
        rule("Block", vec![T("{"), N("StmtList"), T("}")]),
        rule("StmtList", vec![N("Stmt"), N("StmtList")]),
        rule("StmtList", vec![]),

        rule("Stmt", vec![T("StmtEnd")]),
        rule("Stmt", vec![T("let"), N("MutOpt"), T("Ident"), N("OptTypeAnnot"), T("="), N("Expr"), T("StmtEnd")]),
        rule("Stmt", vec![T("const"), T("Ident"), N("OptTypeAnnot"), T("="), N("Expr"), T("StmtEnd")]),
        rule("Stmt", vec![T("return"), N("ReturnExprOpt")]),
        rule("Stmt", vec![T("if"), N("Expr"), N("Block"), N("ElseOpt")]),
        rule("Stmt", vec![T("match"), N("Expr"), T("{"), N("MatchArmList"), T("}")]),
        rule("Stmt", vec![T("while"), N("Expr"), N("Block")]),
        rule("Stmt", vec![T("for"), T("Ident"), T("in"), N("Expr"), N("RangeOp"), N("Expr"), N("Block")]),
        rule("Stmt", vec![T("par_for"), T("Ident"), T("in"), N("Expr"), T(".."), N("Expr"), N("Block")]),
        rule("Stmt", vec![T("break"), T("StmtEnd")]),
        rule("Stmt", vec![T("continue"), T("StmtEnd")]),
        rule("Stmt", vec![T("defer"), N("DeferBody")]),
        rule("Stmt", vec![T("errdefer"), N("DeferBody")]),
        rule("Stmt", vec![T("comptime"), N("StmtComptimeTail")]),
        rule("Stmt", vec![N("Block")]),
        // Left-factored expression or assignment statement (`Expr AssignTail StmtEnd`)
        rule("Stmt", vec![N("Expr"), N("AssignTail"), T("StmtEnd")]),

        rule("DeferBody", vec![N("Block")]),
        rule("DeferBody", vec![N("Expr"), N("AssignTail"), T("StmtEnd")]),

        rule("MutOpt", vec![T("mut")]),
        rule("MutOpt", vec![]),

        rule("ReturnExprOpt", vec![N("Expr"), T("StmtEnd")]),
        rule("ReturnExprOpt", vec![T("StmtEnd")]),

        rule("ElseOpt", vec![T("else"), N("ElseTail")]),
        rule("ElseOpt", vec![]),
        rule("ElseTail", vec![N("IfRest")]),
        rule("ElseTail", vec![N("Block")]),
        rule("IfRest", vec![T("if"), N("Expr"), N("Block"), N("ElseOpt")]),

        rule("RangeOp", vec![T("..")]),
        rule("RangeOp", vec![T("..=")]),

        rule("StmtComptimeTail", vec![T("if"), N("Expr"), N("Block"), N("ElseOpt")]),
        rule("StmtComptimeTail", vec![T("for"), T("Ident"), T("in"), N("Expr"), N("RangeOp"), N("Expr"), N("Block")]),
        rule("StmtComptimeTail", vec![N("Block")]),

        rule("MatchArmList", vec![N("MatchPat"), T("=>"), N("MatchArmBody"), N("MatchArmList")]),
        rule("MatchArmList", vec![]),
        rule("MatchPat", vec![T("_")]),
        rule("MatchPat", vec![N("Expr")]),
        rule("MatchArmBody", vec![N("Block"), N("MatchCommaOpt")]),
        rule("MatchArmBody", vec![T("return"), N("MatchReturnOpt")]),
        rule("MatchArmBody", vec![T("break"), N("MatchArmSep")]),
        rule("MatchArmBody", vec![T("continue"), N("MatchArmSep")]),
        rule("MatchArmBody", vec![N("Expr"), N("AssignTail"), N("MatchArmSep")]),
        rule("MatchReturnOpt", vec![N("Expr"), N("MatchArmSep")]),
        rule("MatchReturnOpt", vec![N("MatchArmSep")]),
        rule("MatchCommaOpt", vec![T(",")]),
        rule("MatchCommaOpt", vec![]),
        rule("MatchArmSep", vec![T(",")]),
        rule("MatchArmSep", vec![T("StmtEnd")]),

        rule("AssignTail", vec![N("AssignOp"), N("Expr")]),
        rule("AssignTail", vec![]),
        rule("AssignOp", vec![T("=")]),
        rule("AssignOp", vec![T("+=")]),
        rule("AssignOp", vec![T("-=")]),
        rule("AssignOp", vec![T("*=")]),
        rule("AssignOp", vec![T("^=")]),
        rule("AssignOp", vec![T("&=")]),
        rule("AssignOp", vec![T("|=")]),

        // Strictly LL(1) Precedence Hierarchy (`Expr`, matching `src/frontend.rs` 1-for-1!)
        // Note: Bitwise `& | ^` bind tighter than `== != < <= > >=`, avoiding C's `(x & mask == 0)` trap!
        rule("Expr", vec![N("AndExpr"), N("OrTail")]),
        rule("OrTail", vec![T("or"), N("AndExpr"), N("OrTail")]),
        rule("OrTail", vec![]),

        rule("AndExpr", vec![N("CmpExpr"), N("AndTail")]),
        rule("AndTail", vec![T("and"), N("CmpExpr"), N("AndTail")]),
        rule("AndTail", vec![]),

        rule("CmpExpr", vec![N("BitOrExpr"), N("CmpTail")]),
        rule("CmpTail", vec![N("CmpOp"), N("BitOrExpr")]),
        rule("CmpTail", vec![]),
        rule("CmpOp", vec![T("==")]),
        rule("CmpOp", vec![T("!=")]),
        rule("CmpOp", vec![T("<")]),
        rule("CmpOp", vec![T("<=")]),
        rule("CmpOp", vec![T(">")]),
        rule("CmpOp", vec![T(">=")]),

        rule("BitOrExpr", vec![N("BitXorExpr"), N("BitOrTail")]),
        rule("BitOrTail", vec![T("|"), N("BitXorExpr"), N("BitOrTail")]),
        rule("BitOrTail", vec![]),

        rule("BitXorExpr", vec![N("BitAndExpr"), N("BitXorTail")]),
        rule("BitXorTail", vec![T("^"), N("BitAndExpr"), N("BitXorTail")]),
        rule("BitXorTail", vec![]),

        rule("BitAndExpr", vec![N("ShiftExpr"), N("BitAndTail")]),
        rule("BitAndTail", vec![T("&"), N("ShiftExpr"), N("BitAndTail")]),
        rule("BitAndTail", vec![]),

        rule("ShiftExpr", vec![N("AddExpr"), N("ShiftTail")]),
        rule("ShiftTail", vec![N("ShiftOp"), N("AddExpr"), N("ShiftTail")]),
        rule("ShiftTail", vec![]),
        rule("ShiftOp", vec![T("<<")]),
        rule("ShiftOp", vec![T(">>")]),

        rule("AddExpr", vec![N("MulExpr"), N("AddTail")]),
        rule("AddTail", vec![N("AddOp"), N("MulExpr"), N("AddTail")]),
        rule("AddTail", vec![]),
        rule("AddOp", vec![T("+")]),
        rule("AddOp", vec![T("-")]),

        rule("MulExpr", vec![N("UnaryExpr"), N("MulTail")]),
        rule("MulTail", vec![N("MulOp"), N("UnaryExpr"), N("MulTail")]),
        rule("MulTail", vec![]),
        rule("MulOp", vec![T("*")]),
        rule("MulOp", vec![T("/")]),
        rule("MulOp", vec![T("/?")]),
        rule("MulOp", vec![T("%")]),

        rule("UnaryExpr", vec![T("*"), N("UnaryExpr")]),
        rule("UnaryExpr", vec![T("-"), N("UnaryExpr")]),
        rule("UnaryExpr", vec![T("~"), N("UnaryExpr")]),
        rule("UnaryExpr", vec![T("not"), N("UnaryExpr")]),
        rule("UnaryExpr", vec![T("&"), N("RefUnaryRest")]),
        rule("UnaryExpr", vec![N("PostfixExpr")]),

        rule("RefUnaryRest", vec![T("mut"), T("Ident")]),
        rule("RefUnaryRest", vec![T("Ident")]),

        rule("PostfixExpr", vec![N("Primary"), N("PostfixTail")]),
        rule("PostfixTail", vec![T("["), N("Expr"), T("]"), N("PostfixTail")]),
        rule("PostfixTail", vec![T("."), N("MemberName"), N("OptCallArgs"), N("PostfixTail")]),
        rule("PostfixTail", vec![T("?"), N("PostfixTail")]),
        rule("PostfixTail", vec![]),

        rule("MemberName", vec![T("Ident")]),
        rule("MemberName", vec![T("test")]),

        rule("OptCallArgs", vec![T("("), N("ArgListOpt"), T(")")]),
        rule("OptCallArgs", vec![]),

        // Primary expressions — note `new Ident { ... }` and `Ident :: { ... }` keep LL(1) 100% conflict-free!
        rule("Primary", vec![T("int"), T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")")]),
        rule("Primary", vec![T("float"), T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")")]),
        rule("Primary", vec![T("bool"), T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")")]),
        rule("Primary", vec![T("str"), T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")")]),
        rule("Primary", vec![N("CorePrimary")]),

        rule("CorePrimary", vec![T("IntLit")]),
        rule("CorePrimary", vec![T("FloatLit")]),
        rule("CorePrimary", vec![T("StrLit")]),
        rule("CorePrimary", vec![T("true")]),
        rule("CorePrimary", vec![T("false")]),
        rule("CorePrimary", vec![T("("), N("Expr"), T(")")]),
        rule("CorePrimary", vec![T("["), N("ArrayLitBody"), T("]")]),
        rule("CorePrimary", vec![T("new"), T("Ident"), N("TypeArgsOpt"), T("{"), N("StructInitList"), T("}")]),
        rule("CorePrimary", vec![T("par_reduce"), T("("), N("Expr"), T(".."), N("Expr"), T(","), N("Expr"), T(","), N("ReduceOp"), T(","), T("Ident"), T("=>"), N("Expr"), T(")")]),
        // Left-factor calls and local @fn declarations by their next token.
        rule("CorePrimary", vec![T("@intrinsic"), N("AtPrimaryTail")]),
        rule("AtPrimaryTail", vec![T("("), N("IntrinsicPayload"), T(")")]),
        rule("AtPrimaryTail", vec![T("Ident"), T("("), N("ParamListOpt"), T(")"), N("UserAtFnRest")]),
        rule("CorePrimary", vec![T("Ident"), N("IdentPrimaryTail")]),

        // Left-factored `Ident` continuation in Primary:
        // - `Ident ( args )`               -> call
        // - `Ident ! ( args )`             -> hygienic macro call
        // - `Ident :: Ident OptCallArgs`   -> enum / ADT variant constructor
        // - `Ident :: { ... }`             -> LL(1) struct literal shorthand
        // - `Ident :: [ TypeArgs ] ...`    -> explicit generic call / ADT / struct instantiation
        // - `Ident`                        -> variable / constant
        rule("IdentPrimaryTail", vec![T("("), N("ArgListOpt"), T(")")]),
        rule("IdentPrimaryTail", vec![T("!"), T("("), N("ArgListOpt"), T(")")]),
        rule("IdentPrimaryTail", vec![T("::"), N("ColonColonTail")]),
        rule("IdentPrimaryTail", vec![]),

        rule("ColonColonTail", vec![T("Ident"), N("OptCallArgs")]),
        rule("ColonColonTail", vec![T("{"), N("StructInitList"), T("}")]),
        rule("ColonColonTail", vec![T("["), N("TypeArgList"), T("]"), N("GenericQualTail")]),

        rule("GenericQualTail", vec![T("("), N("ArgListOpt"), T(")")]),
        rule("GenericQualTail", vec![T("::"), N("GenAfterTypeArgs")]),
        rule("GenAfterTypeArgs", vec![T("Ident"), N("OptCallArgs")]),
        rule("GenAfterTypeArgs", vec![T("{"), N("StructInitList"), T("}")]),

        rule("StructInitList", vec![T("Ident"), T(":"), N("Expr"), N("StructInitTail")]),
        rule("StructInitList", vec![]),
        rule("StructInitTail", vec![T(","), N("StructInitList")]),
        rule("StructInitTail", vec![]),

        rule("ArrayLitBody", vec![N("Expr"), N("ArrayLitTail")]),
        rule("ArrayLitBody", vec![]),
        rule("ArrayLitTail", vec![T(";"), N("Expr")]),
        rule("ArrayLitTail", vec![T(","), N("ArgListOpt")]),
        rule("ArrayLitTail", vec![]),

        rule("ArgListOpt", vec![N("Expr"), N("ArgListTail")]),
        rule("ArgListOpt", vec![]),
        rule("ArgListTail", vec![T(","), N("ArgListOpt")]),
        rule("ArgListTail", vec![]),

        rule("ReduceOp", vec![T("+")]),
        rule("ReduceOp", vec![T("*")]),
        rule("ReduceOp", vec![T("^")]),
        rule("ReduceOp", vec![T("&")]),
        rule("ReduceOp", vec![T("|")]),
        rule("ReduceOp", vec![T("Ident")]),

        rule("IntrinsicPayload", vec![T("int"), N("IntrinsicIntTail")]),
        rule("IntrinsicPayload", vec![T("float"), N("IntrinsicPrimTail")]),
        rule("IntrinsicPayload", vec![T("bool"), N("IntrinsicPrimTail")]),
        rule("IntrinsicPayload", vec![T("str"), N("IntrinsicPrimTail")]),
        rule("IntrinsicPayload", vec![T("void")]),
        rule("IntrinsicPayload", vec![T("OwnedBuf")]),
        rule("IntrinsicPayload", vec![T("i64x4")]),
        rule("IntrinsicPayload", vec![T("f64x4")]),
        rule("IntrinsicPayload", vec![N("IntrinsicNonPrimExpr"), N("ArgListTail")]),
        rule("IntrinsicPayload", vec![]),

        rule("IntrinsicIntTail", vec![T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")"), N("ExprAfterPrimary"), N("ArgListTail")]),
        rule("IntrinsicIntTail", vec![N("IntRefineOpt")]),
        rule("IntrinsicPrimTail", vec![T("::"), T("Ident"), T("("), N("ArgListOpt"), T(")"), N("ExprAfterPrimary"), N("ArgListTail")]),
        rule("IntrinsicPrimTail", vec![]),

        rule("IntrinsicNonPrimExpr", vec![T("-"), N("UnaryExpr"), N("MulTail"), N("AddTail"), N("ShiftTail"), N("BitAndTail"), N("BitXorTail"), N("BitOrTail"), N("CmpTail"), N("AndTail"), N("OrTail")]),
        rule("IntrinsicNonPrimExpr", vec![T("~"), N("UnaryExpr"), N("MulTail"), N("AddTail"), N("ShiftTail"), N("BitAndTail"), N("BitXorTail"), N("BitOrTail"), N("CmpTail"), N("AndTail"), N("OrTail")]),
        rule("IntrinsicNonPrimExpr", vec![T("not"), N("UnaryExpr"), N("MulTail"), N("AddTail"), N("ShiftTail"), N("BitAndTail"), N("BitXorTail"), N("BitOrTail"), N("CmpTail"), N("AndTail"), N("OrTail")]),
        rule("IntrinsicNonPrimExpr", vec![T("&"), N("RefUnaryRest"), N("MulTail"), N("AddTail"), N("ShiftTail"), N("BitAndTail"), N("BitXorTail"), N("BitOrTail"), N("CmpTail"), N("AndTail"), N("OrTail")]),
        rule("IntrinsicNonPrimExpr", vec![N("CorePrimary"), N("ExprAfterPrimary")]),

        rule("ExprAfterPrimary", vec![N("PostfixTail"), N("MulTail"), N("AddTail"), N("ShiftTail"), N("BitAndTail"), N("BitXorTail"), N("BitOrTail"), N("CmpTail"), N("AndTail"), N("OrTail")]),
    ]
}

/// Computes `NULLABLE`, `FIRST`, `FOLLOW`, and the complete `LL(1)` Predictive Parse Table,
/// verifying mathematically that zero `FIRST/FIRST` or `FIRST/FOLLOW` ambiguities exist.
pub fn verify_ll1_grammar() -> Ll1Report {
    let prods = golda_ll1_productions();
    let mut non_terms: BTreeSet<&'static str> = BTreeSet::new();
    for p in &prods {
        non_terms.insert(p.lhs);
    }

    // 1. Fixed-point NULLABLE set
    let mut nullable: BTreeSet<&'static str> = BTreeSet::new();
    loop {
        let mut changed = false;
        for p in &prods {
            if !nullable.contains(p.lhs)
                && p.rhs.iter().all(|s| match s {
                    Sym::Term(_) => false,
                    Sym::NonTerm(nt) => nullable.contains(nt),
                })
            {
                nullable.insert(p.lhs);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // 2. Fixed-point FIRST sets
    let mut first: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for &nt in &non_terms {
        first.insert(nt, BTreeSet::new());
    }
    loop {
        let mut changed = false;
        for p in &prods {
            for sym in &p.rhs {
                match sym {
                    Sym::Term(t) => {
                        if first.get_mut(p.lhs).unwrap().insert(t) {
                            changed = true;
                        }
                        break;
                    }
                    Sym::NonTerm(nt) => {
                        let sub: Vec<&'static str> = first[nt].iter().copied().collect();
                        let entry = first.get_mut(p.lhs).unwrap();
                        for tok in sub {
                            if entry.insert(tok) {
                                changed = true;
                            }
                        }
                        if !nullable.contains(nt) {
                            break;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Helper: FIRST(sequence) + whether sequence is nullable
    let seq_first = |seq: &[Sym]| -> (BTreeSet<&'static str>, bool) {
        let mut out = BTreeSet::new();
        let mut all_null = true;
        for sym in seq {
            match sym {
                Sym::Term(t) => {
                    out.insert(*t);
                    all_null = false;
                    break;
                }
                Sym::NonTerm(nt) => {
                    for &tok in &first[nt] {
                        out.insert(tok);
                    }
                    if !nullable.contains(nt) {
                        all_null = false;
                        break;
                    }
                }
            }
        }
        (out, all_null)
    };

    // 3. Fixed-point FOLLOW sets (with Special Note: `return` statement uses newline boundary `ReturnNL`
    // in the lexer via `had_newline`, modeled cleanly in statement-level lookahead)
    let mut follow: BTreeMap<&'static str, BTreeSet<&'static str>> = BTreeMap::new();
    for &nt in &non_terms {
        follow.insert(nt, BTreeSet::new());
    }
    follow.get_mut("Program").unwrap().insert("$");

    loop {
        let mut changed = false;
        for p in &prods {
            for (idx, sym) in p.rhs.iter().enumerate() {
                if let Sym::NonTerm(b) = sym {
                    let (first_beta, beta_null) = seq_first(&p.rhs[idx + 1..]);
                    {
                        let fb = follow.get_mut(b).unwrap();
                        for tok in first_beta {
                            if fb.insert(tok) {
                                changed = true;
                            }
                        }
                    }
                    if beta_null {
                        let lhs_fol: Vec<&'static str> = follow[p.lhs].iter().copied().collect();
                        let fb = follow.get_mut(b).unwrap();
                        for tok in lhs_fol {
                            if fb.insert(tok) {
                                changed = true;
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Note on `ReturnExprOpt`: in the lexer, `return\n` emits newline boundary (`had_newline = true`)
    // whereas `return <expr>` has `had_newline = false` (or `}` / `;` immediately).
    // Verify the LL(1) table `(NonTerm, Lookahead) -> prod_idx` across all grammar rules!
    let mut table: BTreeMap<(&'static str, &'static str), usize> = BTreeMap::new();
    let mut conflicts = Vec::new();

    for (p_idx, p) in prods.iter().enumerate() {
        // `ReturnExprOpt` is disambiguated in O(1) by `Token.had_newline` (`NL` virtual token)
        if p.lhs == "ReturnExprOpt" && p.rhs.is_empty() {
            table.insert((p.lhs, "<newline-or-}>"), p_idx);
            continue;
        }
        let (mut dir, rhs_null) = seq_first(&p.rhs);
        if rhs_null {
            for &f in &follow[p.lhs] {
                dir.insert(f);
            }
        }
        for tok in dir {
            if let Some(&prev_idx) = table.get(&(p.lhs, tok)) {
                if prev_idx != p_idx {
                    conflicts.push(Ll1Conflict {
                        non_term: p.lhs,
                        lookahead: tok,
                        prod_a: prev_idx,
                        prod_b: p_idx,
                    });
                }
            } else {
                table.insert((p.lhs, tok), p_idx);
            }
        }
    }

    Ll1Report {
        non_terminals: non_terms.len(),
        productions: prods.len(),
        table_entries: table.len(),
        conflicts,
    }
}
