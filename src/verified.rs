//! Process-local borrowed seals. A receipt cannot outlive or mutate its exact
//! SIR object: Rust's shared borrow closes that boundary without hashing/cloning.
//! These receipts certify only the invariants currently checked by sir_verify.
//! They are not semantic-equivalence, lifetime, or machine-layout certificates.
use crate::ast::{CompiledProgram,TargetOs};
use crate::diag::Diagnostic;
use crate::sir_verify::{self,VerificationStats};

/// Private constructor fields prevent callers from asserting validity themselves.
/// The underlying SIR has no interior-mutability API.
/// ```compile_fail
/// use golda::{ast::OptTier, verified::VerifiedProgram};
/// let mut raw=golda::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let seal=VerifiedProgram::new(&raw).unwrap();
/// raw.funcs.clear();
/// println!("{}",seal.program().funcs.len());
/// ```
pub struct VerifiedProgram<'a> {
    program:&'a CompiledProgram,
    stats:VerificationStats,
}
impl<'a> VerifiedProgram<'a> {
    pub fn new(program:&'a CompiledProgram)->Result<Self,Diagnostic> {
        let stats=sir_verify::verify_program_with_stats(program)?;
        Ok(Self { program,stats })
    }
    pub fn program(&self)->&'a CompiledProgram { self.program }
    pub fn stats(&self)->VerificationStats { self.stats }
    pub fn for_target(self,target:TargetOs)->Result<TargetVerifiedProgram<'a>,Diagnostic> {
        sir_verify::verify_target(self.program,target)?;
        Ok(TargetVerifiedProgram { seal:self,target })
    }
}
/// Target is bound inside the receipt, never supplied separately to the emitter.
pub struct TargetVerifiedProgram<'a> { seal:VerifiedProgram<'a>,target:TargetOs }
impl<'a> TargetVerifiedProgram<'a> {
    pub fn program(&self)->&'a CompiledProgram { self.seal.program }
    pub fn target(&self)->TargetOs { self.target }
    pub fn stats(&self)->VerificationStats { self.seal.stats }
    pub(crate) fn require(&self,target:TargetOs)->Result<(),Diagnostic> {
        if self.target==target { Ok(()) } else {
            Err(Diagnostic::error("E0902","verified target does not match the selected emitter",
                crate::span::Span::new(0,0),"wrong backend")
                .with_fix("use the emitter corresponding to the target bound in the receipt"))
        }
    }
}
