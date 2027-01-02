#![allow(dead_code)]
//! Seeded differential model and native driver generator for the real interner.
//!
//! The model deliberately uses only the public slice-6 contract: records are
//! append-only length-prefixed byte strings, IDs carry a lifetime epoch, and
//! handles/views carry the insertion revision.  The generated Golda programs
//! call the real `interner.gld` API; they are not a second implementation.

use golda::{
    ast::{OptTier, TargetOs},
    cpu::CpuFeatures,
};
use std::{
    fmt::Write as _,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const SEED: u64 = 0x6a09e667f3bcc909;
const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Life {
    Empty,
    Live,
    Freed,
}

#[derive(Clone, Debug)]
struct Record {
    bytes: Vec<u8>,
    offset: i64,
}

#[derive(Clone, Debug)]
struct ModelId {
    owner: i64,
    epoch: i64,
    index: i64,
}

#[derive(Clone, Debug)]
struct ModelHandle {
    owner: i64,
    revision: i64,
    index: i64,
}

#[derive(Clone, Debug)]
struct ModelView {
    owner: i64,
    revision: i64,
    index: i64,
    offset: i64,
    length: i64,
}

impl ModelView {
    fn fallback() -> Self {
        Self {
            owner: -1,
            revision: -1,
            index: -1,
            offset: -1,
            length: -1,
        }
    }
}

#[derive(Clone, Debug)]
enum OwnerSpec {
    Current,
    Foreign,
}

#[derive(Clone, Debug)]
enum EpochSpec {
    Current,
    Foreign,
}

#[derive(Clone, Debug)]
enum IdSpec {
    Saved(usize),
    Forged {
        owner: OwnerSpec,
        epoch: EpochSpec,
        index: i64,
    },
}

#[derive(Clone, Debug)]
enum Authority {
    Root,
    Handle(usize),
}

#[derive(Clone, Debug)]
enum Op {
    Intern {
        input: Vec<u8>,
        authority: Authority,
        save_handle: bool,
    },
    ResolveId {
        id: IdSpec,
        save_view: bool,
        read: Option<usize>,
    },
    ResolveHandle {
        handle: usize,
        save_view: bool,
        read: Option<usize>,
    },
    ViewByte {
        view: usize,
        index: usize,
    },
    FreeReinit,
    InitLive,
    Free,
}

#[derive(Default)]
struct Outcome {
    trace: Vec<String>,
    saved_id: Option<usize>,
    saved_handle: Option<usize>,
    saved_view: Option<usize>,
}

struct Model {
    owner: i64,
    epoch: i64,
    revision: i64,
    used: i64,
    records: Vec<Record>,
    life: Life,
    saved_ids: Vec<ModelId>,
    saved_handles: Vec<ModelHandle>,
    saved_views: Vec<ModelView>,
}

impl Model {
    fn new() -> Self {
        Self {
            owner: 0,
            epoch: 0,
            revision: 0,
            used: 0,
            records: Vec::new(),
            life: Life::Empty,
            saved_ids: Vec::new(),
            saved_handles: Vec::new(),
            saved_views: Vec::new(),
        }
    }

    fn init(&mut self, owner: i64) -> i64 {
        if self.life == Life::Live {
            return -22;
        }
        let next_epoch = if self.life == Life::Empty {
            1
        } else {
            self.epoch + 1
        };
        let next_revision = if self.life == Life::Empty {
            0
        } else {
            self.revision + 1
        };
        self.owner = owner;
        self.epoch = next_epoch;
        self.revision = next_revision;
        self.used = 0;
        self.records.clear();
        self.life = Life::Live;
        0
    }

    fn free(&mut self) -> i64 {
        if self.life != Life::Live {
            return -22;
        }
        self.owner = -1;
        self.used = 0;
        self.records.clear();
        self.life = Life::Freed;
        0
    }

    fn check_handle(&self, handle: &ModelHandle, root: bool) -> Result<(), i64> {
        if self.life != Life::Live {
            return Err(-22);
        }
        if handle.owner != self.owner {
            return Err(-18);
        }
        if handle.revision != self.revision {
            return Err(-116);
        }
        if root && handle.index == -1 {
            return Ok(());
        }
        if handle.index < 0 || handle.index >= self.records.len() as i64 {
            return Err(-22);
        }
        Ok(())
    }

    fn handle_for_id(&self, id: &ModelId) -> Result<ModelHandle, i64> {
        if self.life != Life::Live {
            return Err(-22);
        }
        if id.owner != self.owner {
            return Err(-18);
        }
        if id.index < 0 || id.index >= self.records.len() as i64 {
            return Err(-22);
        }
        if id.epoch != self.epoch {
            return Err(-116);
        }
        Ok(ModelHandle {
            owner: id.owner,
            revision: self.revision,
            index: id.index,
        })
    }

    fn view_byte(&self, view: &ModelView, index: usize) -> (i64, i64) {
        let index = index as i64;
        // This is the core's first check, including for a fallback view.
        if index < 0 || index >= view.length {
            return (-22, -1);
        }
        if self.life != Life::Live {
            return (-22, -1);
        }
        if view.owner != self.owner {
            return (-18, -1);
        }
        if view.revision != self.revision {
            return (-116, -1);
        }
        if view.index < 0 || view.index >= self.records.len() as i64 {
            return (-22, -1);
        }
        let record = &self.records[view.index as usize];
        if record.offset != view.offset || record.bytes.len() as i64 != view.length {
            return (-22, -1);
        }
        if index >= record.bytes.len() as i64 {
            return (-22, -1);
        }
        (0, record.bytes[index as usize] as i64)
    }

    fn save_id(&mut self, id: ModelId) -> usize {
        self.saved_ids.push(id);
        self.saved_ids.len() - 1
    }

    fn save_handle(&mut self, handle: ModelHandle) -> usize {
        self.saved_handles.push(handle);
        self.saved_handles.len() - 1
    }

    fn save_view(&mut self, view: ModelView) -> usize {
        self.saved_views.push(view);
        self.saved_views.len() - 1
    }

    fn resolve(
        &self,
        checked: Result<ModelHandle, i64>,
        save_view: bool,
        read: Option<usize>,
        saved_views: &mut Vec<ModelView>,
        outcome: &mut Outcome,
    ) {
        match checked {
            Err(error) => {
                push_fields(outcome, &[error, -1]);
                if let Some(index) = read {
                    let (error, value) = self.view_byte(&ModelView::fallback(), index);
                    push_fields(outcome, &[error, value]);
                }
            }
            Ok(handle) => {
                let record = self.records[handle.index as usize].clone();
                let view = ModelView {
                    owner: self.owner,
                    revision: self.revision,
                    index: handle.index,
                    offset: record.offset,
                    length: record.bytes.len() as i64,
                };
                push_fields(outcome, &[0, view.length]);
                if save_view {
                    saved_views.push(view.clone());
                    outcome.saved_view = Some(saved_views.len() - 1);
                }
                if let Some(index) = read {
                    let (error, value) = self.view_byte(&view, index);
                    push_fields(outcome, &[error, value]);
                }
            }
        }
    }

    fn apply(&mut self, op: &Op) -> Outcome {
        let mut outcome = Outcome::default();
        match op {
            Op::Intern {
                input,
                authority,
                save_handle,
            } => {
                let handle = match authority {
                    Authority::Root => ModelHandle {
                        owner: self.owner,
                        revision: self.revision,
                        index: -1,
                    },
                    Authority::Handle(index) => self.saved_handles[*index].clone(),
                };
                if let Err(error) = self.check_handle(&handle, true) {
                    push_fields(&mut outcome, &[error, -1, -1, -1]);
                    return outcome;
                }
                if let Some(index) = self
                    .records
                    .iter()
                    .position(|record| record.bytes == *input)
                {
                    let id = ModelId {
                        owner: self.owner,
                        epoch: self.epoch,
                        index: index as i64,
                    };
                    push_fields(&mut outcome, &[0, id.owner, id.epoch, id.index]);
                    outcome.saved_id = Some(self.save_id(id.clone()));
                    if *save_handle {
                        let handle = ModelHandle {
                            owner: self.owner,
                            revision: self.revision,
                            index: id.index,
                        };
                        outcome.saved_handle = Some(self.save_handle(handle));
                    }
                    return outcome;
                }
                let index = self.records.len() as i64;
                let offset = self.used + 8;
                self.records.push(Record {
                    bytes: input.clone(),
                    offset,
                });
                self.used += 8 + input.len() as i64;
                self.revision += 1;
                let id = ModelId {
                    owner: self.owner,
                    epoch: self.epoch,
                    index,
                };
                push_fields(&mut outcome, &[0, id.owner, id.epoch, id.index]);
                outcome.saved_id = Some(self.save_id(id.clone()));
                if *save_handle {
                    let handle = ModelHandle {
                        owner: self.owner,
                        revision: self.revision,
                        index: id.index,
                    };
                    outcome.saved_handle = Some(self.save_handle(handle));
                }
            }
            Op::ResolveId {
                id,
                save_view,
                read,
            } => {
                let id = match id {
                    IdSpec::Saved(index) => self.saved_ids[*index].clone(),
                    IdSpec::Forged {
                        owner,
                        epoch,
                        index,
                    } => ModelId {
                        owner: match owner {
                            OwnerSpec::Current => self.owner,
                            OwnerSpec::Foreign => self.owner + 1,
                        },
                        epoch: match epoch {
                            EpochSpec::Current => self.epoch,
                            EpochSpec::Foreign => self.epoch + 1,
                        },
                        index: *index,
                    },
                };
                let checked = self.handle_for_id(&id);
                // `resolve` uses the same saved-view vector as the scenario;
                // the temporary borrow is split to keep the model simple.
                let mut saved_views = std::mem::take(&mut self.saved_views);
                self.resolve(checked, *save_view, *read, &mut saved_views, &mut outcome);
                self.saved_views = saved_views;
            }
            Op::ResolveHandle {
                handle,
                save_view,
                read,
            } => {
                let handle = self.saved_handles[*handle].clone();
                let checked = match self.check_handle(&handle, false) {
                    Ok(()) => Ok(handle.clone()),
                    Err(error) => Err(error),
                };
                let mut saved_views = std::mem::take(&mut self.saved_views);
                self.resolve(checked, *save_view, *read, &mut saved_views, &mut outcome);
                self.saved_views = saved_views;
            }
            Op::ViewByte { view, index } => {
                let (error, value) = self.view_byte(&self.saved_views[*view], *index);
                push_fields(&mut outcome, &[error, value]);
            }
            Op::FreeReinit => {
                let free_status = self.free();
                let init_status = self.init(7);
                push_fields(&mut outcome, &[free_status, init_status]);
            }
            Op::InitLive => {
                let status = self.init(7);
                push_fields(&mut outcome, &[status]);
            }
            Op::Free => {
                let status = self.free();
                push_fields(&mut outcome, &[status]);
            }
        }
        outcome
    }
}

fn push_fields(outcome: &mut Outcome, fields: &[i64]) {
    outcome
        .trace
        .extend(fields.iter().map(|value| value.to_string()));
}

struct Scenario {
    name: String,
    ops: Vec<Op>,
    outcomes: Vec<Outcome>,
    expected: Vec<String>,
    expected_steps: Vec<isize>,
    model: Model,
}

impl Scenario {
    fn new(name: &str) -> Self {
        let mut model = Model::new();
        assert_eq!(model.init(7), 0);
        Self {
            name: name.to_string(),
            ops: Vec::new(),
            outcomes: Vec::new(),
            expected: vec!["-1".to_string(), "0".to_string()],
            expected_steps: vec![-1, -1],
            model,
        }
    }

    fn apply(&mut self, op: Op) {
        let step = self.ops.len() as isize;
        let outcome = self.model.apply(&op);
        self.expected.push(step.to_string());
        self.expected_steps.push(step);
        for field in &outcome.trace {
            self.expected.push(field.clone());
            self.expected_steps.push(step);
        }
        self.outcomes.push(outcome);
        self.ops.push(op);
    }

    fn intern_root(&mut self, input: &[u8], save_handle: bool) {
        self.apply(Op::Intern {
            input: input.to_vec(),
            authority: Authority::Root,
            save_handle,
        });
    }

    fn resolve_id(&mut self, id: IdSpec, read: Option<usize>, save_view: bool) {
        self.apply(Op::ResolveId {
            id,
            save_view,
            read,
        });
    }

    fn resolve_handle(&mut self, handle: usize, read: Option<usize>, save_view: bool) {
        self.apply(Op::ResolveHandle {
            handle,
            save_view,
            read,
        });
    }

    fn view_byte(&mut self, view: usize, index: usize) {
        self.apply(Op::ViewByte { view, index });
    }

    fn free_reinit(&mut self) {
        self.apply(Op::FreeReinit);
    }

    fn init_live(&mut self) {
        self.apply(Op::InitLive);
    }

    fn finish(mut self) -> Self {
        self.apply(Op::Free);
        self
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545f4914f6cdd1d)
    }

    fn index(&mut self, len: usize) -> usize {
        assert!(len > 0);
        (self.next() % len as u64) as usize
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

fn input_pool() -> Vec<Vec<u8>> {
    vec![
        vec![],
        vec![97],
        vec![97, 98],
        vec![0, 255, 65],
        vec![0, 255, 66],
        vec![120, 121, 122],
        vec![1, 2, 3, 4],
    ]
}

fn random_intern(scenario: &mut Scenario, rng: &mut Rng, pool: &[Vec<u8>]) {
    let input = pool[rng.index(pool.len())].clone();
    let save_handle = rng.bool();
    scenario.intern_root(&input, save_handle);
}

fn random_step(scenario: &mut Scenario, rng: &mut Rng, pool: &[Vec<u8>]) {
    match rng.index(7) {
        0 | 1 => random_intern(scenario, rng, pool),
        2 => {
            if scenario.model.saved_ids.is_empty() {
                random_intern(scenario, rng, pool);
            } else {
                let id = rng.index(scenario.model.saved_ids.len());
                let read = Some(rng.index(3));
                let save_view = rng.bool();
                scenario.resolve_id(IdSpec::Saved(id), read, save_view);
            }
        }
        3 => {
            if scenario.model.saved_handles.is_empty() {
                random_intern(scenario, rng, pool);
            } else {
                let handle = rng.index(scenario.model.saved_handles.len());
                let read = Some(rng.index(3));
                let save_view = rng.bool();
                scenario.resolve_handle(handle, read, save_view);
            }
        }
        4 => {
            if !scenario.model.saved_views.is_empty() {
                let view = rng.index(scenario.model.saved_views.len());
                let index = rng.index(3);
                scenario.view_byte(view, index);
            } else if !scenario.model.saved_ids.is_empty() {
                let id = rng.index(scenario.model.saved_ids.len());
                scenario.resolve_id(IdSpec::Saved(id), Some(rng.index(3)), rng.bool());
            } else {
                random_intern(scenario, rng, pool);
            }
        }
        5 => {
            if scenario.model.life == Life::Live {
                scenario.init_live();
            } else {
                random_intern(scenario, rng, pool);
            }
        }
        6 => {
            let owner = if rng.bool() {
                OwnerSpec::Current
            } else {
                OwnerSpec::Foreign
            };
            let epoch = if rng.bool() {
                EpochSpec::Current
            } else {
                EpochSpec::Foreign
            };
            let index = rng.index(3) as i64;
            let read = Some(rng.index(3));
            let save_view = rng.bool();
            scenario.resolve_id(
                IdSpec::Forged {
                    owner,
                    epoch,
                    index,
                },
                read,
                save_view,
            );
        }
        _ => unreachable!(),
    }
}

fn directed_scenarios() -> Vec<Scenario> {
    let mut scenarios = Vec::new();

    let mut dedup = Scenario::new("dedup_binary_empty");
    dedup.intern_root(&[0, 255, 65], true);
    dedup.resolve_handle(0, Some(0), true);
    dedup.intern_root(&[0, 255, 65], false);
    dedup.intern_root(&[], false);
    dedup.intern_root(&[], false);
    dedup.intern_root(&[0, 255, 66], false);
    dedup.resolve_id(IdSpec::Saved(0), Some(1), true);
    dedup.resolve_id(IdSpec::Saved(2), Some(0), false);
    dedup.resolve_id(IdSpec::Saved(4), Some(2), true);
    scenarios.push(dedup.finish());

    let mut stale = Scenario::new("stale_id_lifecycle");
    stale.intern_root(&[97, 98], true);
    stale.resolve_id(IdSpec::Saved(0), Some(0), true);
    stale.free_reinit();
    stale.resolve_id(IdSpec::Saved(0), Some(0), false);
    stale.intern_root(&[120, 121], true);
    stale.resolve_id(IdSpec::Saved(0), Some(0), false);
    stale.resolve_id(IdSpec::Saved(1), Some(0), true);
    stale.resolve_handle(0, Some(0), false);
    stale.view_byte(0, 0);
    scenarios.push(stale.finish());

    let mut forged = Scenario::new("live_and_forged_ids");
    forged.intern_root(&[120, 121], false);
    forged.init_live();
    forged.resolve_id(
        IdSpec::Forged {
            owner: OwnerSpec::Current,
            epoch: EpochSpec::Current,
            index: 0,
        },
        Some(0),
        false,
    );
    forged.resolve_id(
        IdSpec::Forged {
            owner: OwnerSpec::Current,
            epoch: EpochSpec::Foreign,
            index: 0,
        },
        Some(0),
        false,
    );
    forged.resolve_id(
        IdSpec::Forged {
            owner: OwnerSpec::Foreign,
            epoch: EpochSpec::Current,
            index: 0,
        },
        Some(0),
        false,
    );
    scenarios.push(forged.finish());

    let mut handles = Scenario::new("handle_mutation");
    handles.intern_root(&[97, 98], true);
    handles.resolve_handle(0, Some(0), true);
    handles.intern_root(&[99, 100], true);
    handles.resolve_handle(0, Some(0), false);
    handles.view_byte(0, 0);
    handles.resolve_id(IdSpec::Saved(0), Some(0), true);
    handles.resolve_handle(1, Some(0), false);
    scenarios.push(handles.finish());

    scenarios
}

fn seeded_scenarios() -> Vec<Scenario> {
    let pool = input_pool();
    let mut rng = Rng::new(SEED);
    let mut scenarios = Vec::new();
    for scenario_index in 0..3 {
        let mut scenario = Scenario::new(&format!("seeded_{scenario_index}"));
        random_intern(&mut scenario, &mut rng, &pool);
        for _ in 0..3 {
            random_step(&mut scenario, &mut rng, &pool);
        }
        scenario.free_reinit();
        // Resolve an old ID before the new lifetime has an entry.
        let old_id = scenario.model.saved_ids.len() - 1;
        scenario.resolve_id(IdSpec::Saved(old_id), Some(0), false);
        random_intern(&mut scenario, &mut rng, &pool);
        random_step(&mut scenario, &mut rng, &pool);
        scenarios.push(scenario.finish());
    }
    scenarios
}

fn build_scenarios() -> Vec<Scenario> {
    let mut scenarios = directed_scenarios();
    scenarios.extend(seeded_scenarios());
    scenarios
}

struct AuxLayout {
    ids: usize,
    handles: usize,
    views: usize,
    words: usize,
}

impl AuxLayout {
    fn new(scenario: &Scenario) -> Self {
        let ids = scenario.model.saved_ids.len();
        let handles = scenario.model.saved_handles.len();
        let views = scenario.model.saved_views.len();
        Self {
            ids,
            handles,
            views,
            words: (ids * 3 + handles * 3 + views * 5).max(1),
        }
    }

    fn id(&self, index: usize) -> usize {
        index * 3
    }

    fn handle(&self, index: usize) -> usize {
        self.ids * 3 + index * 3
    }

    fn view(&self, index: usize) -> usize {
        self.ids * 3 + self.handles * 3 + index * 5
    }
}

fn input_expression(input: &[u8], declaration: &str) -> String {
    if input.is_empty() {
        format!("(&{declaration}).slice(0, 0)")
    } else {
        format!("&{declaration}")
    }
}

fn id_expression(id: &IdSpec, layout: &AuxLayout) -> String {
    match id {
        IdSpec::Saved(index) => {
            let at = layout.id(*index);
            format!(
                "Id::{{owner_id: aux[{at}], epoch: aux[{}] , index: aux[{}]}}",
                at + 1,
                at + 2
            )
        }
        IdSpec::Forged {
            owner,
            epoch,
            index,
        } => {
            let owner = match owner {
                OwnerSpec::Current => "state[0]",
                OwnerSpec::Foreign => "state[0] + 1",
            };
            let epoch = match epoch {
                EpochSpec::Current => "state[16]",
                EpochSpec::Foreign => "state[16] + 1",
            };
            format!("Id::{{owner_id: {owner}, epoch: {epoch}, index: {index}}}")
        }
    }
}

fn handle_expression(handle: usize, layout: &AuxLayout) -> String {
    let at = layout.handle(handle);
    format!(
        "StringHandle::{{owner_id: aux[{at}], revision: aux[{}] , index: aux[{}]}}",
        at + 1,
        at + 2
    )
}

fn view_expression(view: usize, layout: &AuxLayout) -> String {
    let at = layout.view(view);
    format!(
        "StringView::{{owner_id: aux[{at}], revision: aux[{}], index: aux[{}], offset: aux[{}], length: aux[{}]}}",
        at + 1,
        at + 2,
        at + 3,
        at + 4
    )
}

/// Generate one small native function per operation.  The only linear value
/// in `main` is the current owner; all saved IDs, handles, and views live in
/// one scalar metadata array.  This is program division, not a change to the
/// interner contract or to any expected result.
fn generate_golda(scenario: &Scenario) -> String {
    let layout = AuxLayout::new(scenario);
    let mut out = String::new();
    out.push_str("import \"interner.gld\"\n");
    out.push_str(
        "fn seed_init(state: &mut [int]) -> OwnedBuf {\n    let initialized = init_with_capacity(state, 7, 64)\n    println(initialized.error)\n    return initialized.storage\n}\n",
    );

    for (step, op) in scenario.ops.iter().enumerate() {
        let outcome = &scenario.outcomes[step];
        if matches!(op, Op::Free) {
            writeln!(
                out,
                "fn seed_op_{step}(storage: OwnedBuf, state: &mut [int]) -> int {{\n    return free_interner(storage, state)\n}}\n"
            )
            .unwrap();
            continue;
        }
        writeln!(
            out,
            "fn seed_op_{step}(storage: OwnedBuf, state: &mut [int], aux: &mut [int]) -> OwnedBuf {{"
        )
        .unwrap();
        match op {
            Op::Intern {
                input, authority, ..
            } => {
                let declaration_len = input.len().max(1);
                let bytes = if input.is_empty() {
                    "u8(0)".to_string()
                } else {
                    input
                        .iter()
                        .map(|byte| format!("u8({byte})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                writeln!(out, "    let input: [u8; {declaration_len}] = [{bytes}]").unwrap();
                let input_expr = input_expression(input, "input");
                match authority {
                    Authority::Root => {
                        out.push_str(
                            "    let handle = root_handle(state).unwrap_or(fallback_handle())\n",
                        );
                    }
                    Authority::Handle(index) => {
                        writeln!(
                            out,
                            "    let handle = {}",
                            handle_expression(*index, &layout)
                        )
                        .unwrap();
                    }
                }
                writeln!(
                    out,
                    "    let result = intern(storage, state, {input_expr}, handle)"
                )
                .unwrap();
                out.push_str(
                    "    println(result.error)\n    println(result.id.owner_id)\n    println(result.id.epoch)\n    println(result.id.index)\n",
                );
                if let Some(saved) = outcome.saved_id {
                    let at = layout.id(saved);
                    writeln!(
                        out,
                        "    if result.error == 0 {{\n        aux[{at}] = result.id.owner_id\n        aux[{}] = result.id.epoch\n        aux[{}] = result.id.index\n    }}",
                        at + 1,
                        at + 2
                    )
                    .unwrap();
                }
                if let Some(saved) = outcome.saved_handle {
                    let at = layout.handle(saved);
                    writeln!(
                        out,
                        "    if result.error == 0 {{\n        aux[{at}] = result.id.owner_id\n        aux[{}] = state[1]\n        aux[{}] = result.id.index\n    }}",
                        at + 1,
                        at + 2
                    )
                    .unwrap();
                }
                out.push_str("    return result.storage\n");
            }
            Op::ResolveId { id, read, .. } => {
                writeln!(out, "    let id = {}", id_expression(id, &layout)).unwrap();
                out.push_str(
                    "    let resolved = resolve_id(storage, state, id)\n    println(resolved.error)\n    println(resolved.view.length)\n",
                );
                if let Some(saved) = outcome.saved_view {
                    let at = layout.view(saved);
                    writeln!(
                        out,
                        "    if resolved.error == 0 {{\n        aux[{at}] = resolved.view.owner_id\n        aux[{}] = resolved.view.revision\n        aux[{}] = resolved.view.index\n        aux[{}] = resolved.view.offset\n        aux[{}] = resolved.view.length\n    }}",
                        at + 1,
                        at + 2,
                        at + 3,
                        at + 4
                    )
                    .unwrap();
                }
                out.push_str("    let view = resolved.view\n");
                if let Some(index) = read {
                    writeln!(
                        out,
                        "    let byte = view_byte(resolved.storage, state, view, {index})\n    println(byte.error)\n    println(byte.value)\n    return byte.storage\n"
                    )
                    .unwrap();
                } else {
                    out.push_str("    return resolved.storage\n");
                }
            }
            Op::ResolveHandle { handle, read, .. } => {
                writeln!(
                    out,
                    "    let handle = {}",
                    handle_expression(*handle, &layout)
                )
                .unwrap();
                out.push_str(
                    "    let resolved = resolve(storage, state, handle)\n    println(resolved.error)\n    println(resolved.view.length)\n",
                );
                if let Some(saved) = outcome.saved_view {
                    let at = layout.view(saved);
                    writeln!(
                        out,
                        "    if resolved.error == 0 {{\n        aux[{at}] = resolved.view.owner_id\n        aux[{}] = resolved.view.revision\n        aux[{}] = resolved.view.index\n        aux[{}] = resolved.view.offset\n        aux[{}] = resolved.view.length\n    }}",
                        at + 1,
                        at + 2,
                        at + 3,
                        at + 4
                    )
                    .unwrap();
                }
                out.push_str("    let view = resolved.view\n");
                if let Some(index) = read {
                    writeln!(
                        out,
                        "    let byte = view_byte(resolved.storage, state, view, {index})\n    println(byte.error)\n    println(byte.value)\n    return byte.storage\n"
                    )
                    .unwrap();
                } else {
                    out.push_str("    return resolved.storage\n");
                }
            }
            Op::ViewByte { view, index } => {
                writeln!(
                    out,
                    "    let view = {}\n    let byte = view_byte(storage, state, view, {index})\n    println(byte.error)\n    println(byte.value)\n    return byte.storage\n",
                    view_expression(*view, &layout)
                )
                .unwrap();
            }
            Op::FreeReinit => {
                out.push_str(
                    "    println(free_interner(storage, state))\n    let reinitialized = init_with_capacity(state, 7, 64)\n    println(reinitialized.error)\n    return reinitialized.storage\n",
                );
            }
            Op::InitLive => {
                out.push_str(
                    "    let refused = init_with_capacity(state, 7, 64)\n    println(refused.error)\n    free_buf(refused.storage)\n    return storage\n",
                );
            }
            Op::Free => unreachable!(),
        }
        out.push_str("}\n");
    }

    writeln!(out, "fn main() {{").unwrap();
    out.push_str("    let mut state: [int; INTERN_STATE_WORDS] = [0; INTERN_STATE_WORDS]\n");
    writeln!(
        out,
        "    let mut aux: [int; {}] = [0; {}]",
        layout.words, layout.words
    )
    .unwrap();
    out.push_str("    println(-1)\n    let mut storage = seed_init(&mut state)\n");
    for (step, op) in scenario.ops.iter().enumerate() {
        writeln!(out, "    println({step})").unwrap();
        if matches!(op, Op::Free) {
            writeln!(out, "    println(seed_op_{step}(storage, &mut state))").unwrap();
        } else {
            writeln!(
                out,
                "    storage = seed_op_{step}(storage, &mut state, &mut aux)"
            )
            .unwrap();
        }
    }
    out.push_str("}\n");
    out
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Stage {
    root: PathBuf,
}

impl Stage {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "golda_interner_seeded_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        let core = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("selfhost/core");
        for name in [
            "storage.gld",
            "vector.gld",
            "byte_builder.gld",
            "arena.gld",
            "arith.gld",
        ] {
            fs::copy(core.join(name), root.join(name)).unwrap();
        }
        let interner = fs::read_to_string(core.join("interner.gld")).unwrap();
        let kept = interner
            .lines()
            .filter(|line| !line.trim_start().starts_with("fn main()"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(root.join("interner.gld"), kept).unwrap();
        Self { root }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_native(stage: &Stage, label: &str, source: &str, tier: OptTier) -> Vec<String> {
    let source_path = stage.root.join(format!("{label}.gld"));
    fs::write(&source_path, source).unwrap();
    // Keep a disposable copy for minimal reproducers when a compiler budget
    // or a differential assertion fails.
    let _ = fs::write(
        std::env::temp_dir().join(format!("golda-seeded-{label}.gld")),
        source,
    );
    let binary = stage.root.join(format!("{label}_{tier:?}"));
    golda::compile_file_to_path_with_options(
        &source_path,
        &binary,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|error| {
        panic!(
            "seeded native compile {label} {tier:?}: {error}; source={}",
            source_path.display()
        )
    });
    let output = crate::spawn::output_executable(&binary);
    assert!(
        output.status.success(),
        "seeded native run {label} {tier:?}: status={:?} stdout={} stderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|line| line.trim().to_string())
        .collect()
}

fn mismatch_report(
    scenario: &Scenario,
    tier: OptTier,
    expected: &[String],
    actual: &[String],
) -> String {
    let difference = expected
        .iter()
        .zip(actual.iter())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| expected.len().min(actual.len()));
    let step = scenario
        .expected_steps
        .get(difference)
        .copied()
        .unwrap_or(-1);
    let minimal = if step >= 0 {
        format!("{:?}", &scenario.ops[..=step as usize])
    } else {
        "[]".to_string()
    };
    format!(
        "seed={SEED:#x} scenario={} tier={tier:?} step={step}\noperation={:?}\nminimal_ops={minimal}\nexpected_line={:?}\nactual_line={:?}\nexpected={expected:#?}\nactual={actual:#?}",
        scenario.name,
        scenario.ops.get(step as usize),
        expected.get(difference),
        actual.get(difference),
    )
}

pub fn run_all() {
    let scenarios = build_scenarios();
    let stage = Stage::new();
    let only = std::env::var("GOLDA_SEEDED_ONLY").ok();
    let tier_only = std::env::var("GOLDA_SEEDED_TIER").ok();
    let report_path = std::env::var("GOLDA_SEEDED_REPORT").ok();
    let mut report = String::new();
    writeln!(report, "seed={SEED:#x}").unwrap();
    for scenario in &scenarios {
        if only.as_ref().is_some_and(|name| name != &scenario.name) {
            continue;
        }
        writeln!(
            report,
            "scenario={} operations={}",
            scenario.name,
            scenario.ops.len()
        )
        .unwrap();
        for (step, op) in scenario.ops.iter().enumerate() {
            writeln!(report, "  op[{step}]={op:?}").unwrap();
        }
        let source = generate_golda(scenario);
        for tier in TIERS {
            if tier_only
                .as_ref()
                .is_some_and(|wanted| format!("{tier:?}") != *wanted)
            {
                continue;
            }
            let label = format!("{}_{tier:?}", scenario.name);
            let actual = run_native(&stage, &label, &source, tier);
            if actual != scenario.expected {
                let report = mismatch_report(scenario, tier, &scenario.expected, &actual);
                let _ = fs::write(
                    std::env::temp_dir()
                        .join(format!("golda-seeded-mismatch-{}.txt", scenario.name)),
                    &report,
                );
                panic!("{report}");
            }
            writeln!(report, "  tier={tier:?} trace={}", actual.join(",")).unwrap();
        }
    }
    if let Some(path) = report_path {
        fs::write(path, report).unwrap();
    }
}
