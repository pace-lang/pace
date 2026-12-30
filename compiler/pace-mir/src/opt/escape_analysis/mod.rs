mod escape;
mod promote;
#[cfg(test)]
mod tests;

pub(crate) use std::collections::{HashMap, HashSet};

pub(crate) use pace_hir::HirId;
pub(crate) use pace_ty::Ty;

pub(crate) use crate::mir::{
    Local, Lvalue, MirBody, MirFunction, MirProgram, Rvalue, Statement, Terminator,
};

pub struct EscapeAnalyzer;

impl EscapeAnalyzer {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        let trivial_classes = Self::find_trivial_classes(program);
        let summaries = Self::compute_param_summaries(program);

        if !program.class_defs.is_empty() {
            for func in &mut program.functions {
                if Self::optimize_body(
                    &mut func.body,
                    &trivial_classes,
                    &program.class_defs,
                    &program.actor_defs,
                    &summaries,
                    program.class_vtables.values(),
                ) {
                    changed = true;
                }
            }
            if Self::optimize_body(
                &mut program.main_body,
                &trivial_classes,
                &program.class_defs,
                &program.actor_defs,
                &summaries,
                program.class_vtables.values(),
            ) {
                changed = true;
            }
        }

        for func in &mut program.functions {
            if Self::elide_borrowed_list_reads(&mut func.body, &summaries) {
                changed = true;
            }
        }
        if Self::elide_borrowed_list_reads(&mut program.main_body, &summaries) {
            changed = true;
        }

        let closure_env_has_rc: HashSet<String> = program
            .functions
            .iter()
            .filter(|f| {
                f.env_layout
                    .as_ref()
                    .is_some_and(|layout| layout.iter().any(|(_, ty)| Self::is_arc_release_ty(ty)))
            })
            .map(|f| f.name.clone())
            .collect();

        for func in &mut program.functions {
            if Self::promote_closures_in_body(
                &mut func.body,
                &summaries,
                program.class_vtables.values(),
                &closure_env_has_rc,
            ) {
                changed = true;
            }
            if Self::promote_boxes_in_body(&mut func.body) {
                changed = true;
            }
        }
        if Self::promote_closures_in_body(
            &mut program.main_body,
            &summaries,
            program.class_vtables.values(),
            &closure_env_has_rc,
        ) {
            changed = true;
        }
        if Self::promote_boxes_in_body(&mut program.main_body) {
            changed = true;
        }

        // Always use atomic ARC for heap objects; non-atomic thread-local ARC is unsound
        // across indirect aliases, containers, closures, and async/actor boundaries.
        program.thread_local_locals.clear();

        changed
    }

    fn find_trivial_classes(program: &MirProgram) -> HashSet<HirId> {
        let mut custom_deinits: HashSet<String> = HashSet::new();
        for f in &program.functions {
            if f.name.ends_with("_deinit") || f.name == "deinit" {
                custom_deinits.insert(f.name.clone());
            }
        }

        let mut trivial = HashSet::new();
        for (id, fields) in &program.class_defs {
            let has_ref_field = fields
                .iter()
                .any(|f| !matches!(f.ty, Ty::Int | Ty::Float | Ty::Bool));
            if has_ref_field {
                continue;
            }
            let has_custom = program
                .class_vtables
                .get(id)
                .is_some_and(|vt| vt.iter().any(|e| custom_deinits.contains(&e.mangled_name)));
            if !has_custom {
                trivial.insert(*id);
            }
        }
        trivial
    }

    fn compute_param_summaries(program: &MirProgram) -> HashMap<String, Vec<bool>> {
        // true = parameter does NOT escape
        let mut summaries: HashMap<String, Vec<bool>> = HashMap::new();
        let fn_map: HashMap<String, &MirFunction> = program
            .functions
            .iter()
            .map(|f| (f.name.clone(), f))
            .collect();

        for f in &program.functions {
            summaries.insert(f.name.clone(), vec![!f.is_async; f.params.len()]);
        }

        // Fixed-point iteration
        loop {
            let mut changed = false;
            for f in &program.functions {
                if f.is_async {
                    continue;
                }
                let mut new_safe = Vec::with_capacity(f.params.len());
                for &param_local in &f.params {
                    let safe = !Self::local_escapes_in_body(
                        &f.body,
                        param_local,
                        f.name.ends_with("_init") && param_local == f.params[0],
                        &summaries,
                        &fn_map,
                        program.class_vtables.values(),
                    );
                    new_safe.push(safe);
                }
                if summaries.get(&f.name) != Some(&new_safe) {
                    summaries.insert(f.name.clone(), new_safe);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        summaries
    }
}

impl Default for EscapeAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
