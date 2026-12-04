//! Bounded, process-local whole-function scalar capsules. Not arbitrary CFG
//! extraction and not a proof system. A capsule owns independently prepared
//! baseline/candidate snapshots, explicit cases, and tree-control outcomes.
//! No hash/name-only cache key or caller-supplied 'verified' flag is accepted.
use crate::ast::CompiledProgram;
use crate::oracle_vm::{PreparedProgram, Scratch};
use crate::reference_eval::{self, EvalError, Value};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct Case { pub id: u64, pub arguments: Vec<Value>, pub fuel: usize }
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Engines {
    pub tree: Result<Value, EvalError>,
    pub bytecode: Result<Value, EvalError>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    AgreeOnCase { value: Value },
    Mismatch { baseline: Value, candidate: Value },
    OracleDisagreement,
    Inconclusive,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReport {
    pub id: u64, pub baseline: Engines, pub candidate: Engines, pub verdict: Verdict,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report { pub cases: Vec<CaseReport> }
impl Report {
    pub fn agreements(&self) -> usize { self.cases.iter().filter(|c|matches!(c.verdict,Verdict::AgreeOnCase {..})).count() }
    pub fn inconclusive(&self) -> usize { self.cases.iter().filter(|c|c.verdict==Verdict::Inconclusive).count() }
    pub fn has_mismatch(&self) -> bool {
        self.cases.iter().any(|c|matches!(c.verdict,Verdict::Mismatch {..}|Verdict::OracleDisagreement))
    }
}
struct CapturedCase {
    input: Case, baseline_tree: Result<Value, EvalError>, candidate_tree: Result<Value, EvalError>,
}
pub struct ScalarCapsule {
    baseline: PreparedProgram, candidate: PreparedProgram,
    name: String, cases: Vec<CapturedCase>,
}
impl ScalarCapsule {
    /// Captures the entire prepared scalar environment, including transitive
    /// callees, not just a function name or signature. Metadata not used by this
    /// scalar model is not certified. Limits are intentionally small and fixed:
    /// <=64 cases, <=4096 arguments/case, <=1M total fuel PER side/engine.
    /// Tree and bytecode use the same semantic fuel units on their common subset.
    pub fn capture(baseline: &CompiledProgram, candidate: &CompiledProgram, name: &str, cases: &[Case]) -> Result<Self, EvalError> {
        if cases.len()>64 || name.len()>1024 { return Err(EvalError::ResourceLimit); }
        let mut ids=HashSet::new();let mut budget=1_000_000usize;
        for c in cases {
            if c.arguments.len()>4096 { return Err(EvalError::ResourceLimit); }
            budget=budget.checked_sub(c.fuel).ok_or(EvalError::ResourceLimit)?;
            if !ids.insert(c.id) { return Err(EvalError::Type); }
        }
        // Check preparation limits before running the recursive control oracle.
        let baseline_vm=PreparedProgram::new(baseline)?;
        let candidate_vm=PreparedProgram::new(candidate)?;
        let captured=cases.iter().map(|c| CapturedCase {
            baseline_tree: reference_eval::evaluate(baseline,name,&c.arguments,&mut {c.fuel}),
            candidate_tree: reference_eval::evaluate(candidate,name,&c.arguments,&mut {c.fuel}),
            input: c.clone(),
        }).collect();
        Ok(Self {baseline:baseline_vm,candidate:candidate_vm,name:name.to_owned(),cases:captured})
    }
    /// Re-executes exact owned snapshots using reusable scratch. No persistent
    /// cache, source re-resolution, runtime I/O or host pointer observations.
    pub fn replay(&self) -> Report {
        let mut left=Scratch::default();let mut right=Scratch::default();
        Report { cases:self.cases.iter().map(|case| {
            let c=&case.input;
            let baseline=Engines {
                tree:case.baseline_tree.clone(),
                bytecode:self.baseline.execute(&self.name,&c.arguments,&mut {c.fuel},&mut left),
            };
            let candidate=Engines {
                tree:case.candidate_tree.clone(),
                bytecode:self.candidate.execute(&self.name,&c.arguments,&mut {c.fuel},&mut right),
            };
            let verdict=verdict(&baseline,&candidate);
            CaseReport {id:c.id,baseline,candidate,verdict}
        }).collect() }
    }
}
fn verdict(a:&Engines,b:&Engines)->Verdict {
    // Two successful executions of the SAME snapshot disagree: an oracle bug,
    // not a translation mismatch and never evidence permitting optimization.
    if matches!((&a.tree,&a.bytecode),(Ok(x),Ok(y)) if x!=y)
        || matches!((&b.tree,&b.bytecode),(Ok(x),Ok(y)) if x!=y) {
        return Verdict::OracleDisagreement;
    }
    match (&a.tree,&a.bytecode,&b.tree,&b.bytecode) {
        (Ok(a),Ok(av),Ok(b),Ok(bv)) if a==av && b==bv => {
            if a==b {Verdict::AgreeOnCase {value:a.clone()}}
            else {Verdict::Mismatch {baseline:a.clone(),candidate:b.clone()}}
        }
        _=>Verdict::Inconclusive,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oracle_disagreement_is_not_translation_evidence() {
        let a=Engines {tree:Ok(Value::Int(1)),bytecode:Ok(Value::Int(2))};
        assert_eq!(verdict(&a,&a),Verdict::OracleDisagreement);
        let unknown=Engines {tree:Err(EvalError::Fuel),bytecode:Err(EvalError::Fuel)};
        assert_eq!(verdict(&unknown,&unknown),Verdict::Inconclusive);
        let partial=Engines {tree:Err(EvalError::ResourceLimit),bytecode:Ok(Value::Int(1))};
        assert_eq!(verdict(&partial,&partial),Verdict::Inconclusive);
    }
}
