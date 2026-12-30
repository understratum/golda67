//! Scoped accounting for the SIR verifier.
//!
//! The legacy verifier entry points do not install a guard and therefore do
//! not charge anything.  `verify_program_*_with_budget` installs one guard for
//! the complete verifier invocation.  Nested verifier helpers observe that
//! guard, which is important because effects, initialization and lifetime
//! analysis call one another rather than forming independent invocations.
//!
//! Only the existing AST-node and CTFE-work axes are used here.  A visited
//! SIR/graph node charges one node and one work unit; non-AST dataflow steps
//! charge work only.  The optional per-pass trace is measurement metadata, not
//! another budget axis.

use crate::diag::Diagnostic;
use crate::input_budgets::InvocationBudget;
use crate::span::Span;
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PassWork {
    pub pass: &'static str,
    pub nodes: usize,
    pub work: usize,
}

struct Active {
    budget: InvocationBudget,
    pass: &'static str,
    work: BTreeMap<&'static str, (usize, usize)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Active>> = RefCell::new(None);
}

/// Restores the previous invocation context on every return path.
pub(crate) struct Guard {
    previous: Option<Active>,
}

impl Guard {
    pub(crate) fn new(budget: &InvocationBudget) -> Self {
        let previous = ACTIVE.with(|slot| {
            slot.replace(Some(Active {
                budget: budget.clone(),
                pass: "verifier",
                work: BTreeMap::new(),
            }))
        });
        Self { previous }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        ACTIVE.with(|slot| {
            *slot.borrow_mut() = self.previous.take();
        });
    }
}

/// Return a clone of the active budget, if this thread is in a budgeted
/// verifier invocation.  The clone shares the same sticky counters.
pub(crate) fn current() -> Option<InvocationBudget> {
    ACTIVE.with(|slot| {
        slot.borrow().as_ref().map(|active| active.budget.clone())
    })
}

pub(crate) fn is_current(budget: &InvocationBudget) -> bool {
    ACTIVE.with(|slot| {
        slot.borrow().as_ref().is_some_and(|active| active.budget.same_state(budget))
    })
}

/// Select the pass name used by the measurement trace.  This is a no-op for
/// legacy callers and for callers which do not have an active guard.
pub(crate) fn set_pass(pass: &'static str) {
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            active.pass = pass;
        }
    });
}

fn record(active: &mut Active, nodes: usize, work: usize) {
    let entry = active.work.entry(active.pass).or_insert((0, 0));
    // A successful InvocationBudget charge bounds the corresponding counter,
    // so these trace additions cannot exceed the checked budget counter.
    entry.0 += nodes;
    entry.1 += work;
}

pub(crate) fn charge_nodes(amount: usize, span: Span) -> Result<(), Diagnostic> {
    let result = ACTIVE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(active) = slot.as_mut() else { return None; };
        let budget = active.budget.clone();
        let result = budget.charge_ast_nodes(amount);
        if result.is_ok() {
            record(active, amount, 0);
        }
        Some((budget, result))
    });
    match result {
        Some((budget, result)) => result.map_err(|error| {
            budget.resource_diagnostic(span, &error)
        }),
        None => Ok(()),
    }
}

pub(crate) fn charge_work(amount: usize, span: Span) -> Result<(), Diagnostic> {
    let result = ACTIVE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(active) = slot.as_mut() else { return None; };
        let budget = active.budget.clone();
        let result = budget.charge_ctfe_work(amount);
        if result.is_ok() {
            record(active, 0, amount);
        }
        Some((budget, result))
    });
    match result {
        Some((budget, result)) => result.map_err(|error| {
            budget.resource_diagnostic(span, &error)
        }),
        None => Ok(()),
    }
}

/// Charge one visited node and its traversal work before entering its body.
pub(crate) fn charge_node(span: Span) -> Result<(), Diagnostic> {
    charge_nodes(1, span).and_then(|()| charge_work(1, span))
}

/// Record charges made directly through an `InvocationBudget` by an existing
/// budgeted helper (notably async safety), without charging them a second time.
pub(crate) fn note_if_current(budget: &InvocationBudget, nodes: usize, work: usize) {
    if !is_current(budget) {
        return;
    }
    ACTIVE.with(|slot| {
        if let Some(active) = slot.borrow_mut().as_mut() {
            record(active, nodes, work);
        }
    });
}

/// Measurement-only view of charges by verifier pass.  It is used by the
/// verifier's unit probes and does not affect accounting or control flow.
#[cfg(test)]
pub(crate) fn pass_work() -> Vec<PassWork> {
    ACTIVE.with(|slot| {
        slot.borrow().as_ref().map(|active| {
            active.work.iter().map(|(pass, (nodes, work))| PassWork {
                pass,
                nodes: *nodes,
                work: *work,
            }).collect()
        }).unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_guards_restore_the_previous_pass_trace() {
        let outer = InvocationBudget::new();
        let inner = InvocationBudget::new();
        {
            let _outer_guard = Guard::new(&outer);
            set_pass("outer");
            charge_work(2, Span::new(0, 0)).unwrap();
            {
                let _inner_guard = Guard::new(&inner);
                set_pass("inner");
                charge_node(Span::new(0, 0)).unwrap();
                assert_eq!(pass_work(), vec![PassWork {
                    pass: "inner", nodes: 1, work: 1,
                }]);
            }
            assert_eq!(pass_work(), vec![PassWork {
                pass: "outer", nodes: 0, work: 2,
            }]);
        }
        assert!(pass_work().is_empty());
    }
}
