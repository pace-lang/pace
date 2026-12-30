use crate::mir::*;
use pace_ty::Ty;

use super::MirBuilder;

impl<'a> MirBuilder<'a> {
    pub fn build_block(&mut self, block: &pace_hir::Block) {
        let (_, is_inner_scope) = self.build_block_with_tail(block, false);
        self.pop_and_release_scope(is_inner_scope);
    }

    pub(super) fn push_scope(&mut self) {
        self.scope_stack.push(Vec::new());
        self.defer_stack.push(Vec::new());
    }

    pub(super) fn run_defer_blocks(&mut self, defers: Vec<pace_hir::Block>) {
        for defer_block in defers.into_iter().rev() {
            if self.blocks[self.current_block.0 as usize]
                .terminator
                .is_none()
            {
                self.build_block(&defer_block);
            }
        }
    }

    pub(super) fn pop_scope_raw(&mut self) -> (Vec<Local>, Vec<pace_hir::Block>) {
        let defers = self.defer_stack.pop().unwrap_or_else(|| {
            eprintln!("ICE: empty defer stack when popping scope");
            Vec::new()
        });
        let locals = self.scope_stack.pop().unwrap_or_else(|| {
            eprintln!("ICE: empty scope stack when popping scope");
            Vec::new()
        });
        debug_assert_eq!(self.scope_stack.len(), self.defer_stack.len());
        (locals, defers)
    }

    pub(super) fn pop_scope_discard_defers(&mut self) {
        let _ = self.pop_scope_raw();
    }

    pub(super) fn build_block_with_tail(
        &mut self,
        block: &pace_hir::Block,
        capture_tail: bool,
    ) -> (Option<Local>, bool) {
        self.push_scope();
        let is_inner_scope = self.scope_stack.len() > 1;
        if block.statements.is_empty() {
            return (None, is_inner_scope);
        }
        let last_idx = block.statements.len() - 1;
        let mut diverged = false;
        for stmt in &block.statements[..last_idx] {
            if self.build_stmt(stmt) {
                diverged = true;
                break;
            }
        }
        let mut tail_local = None;
        if !diverged {
            match &block.statements[last_idx] {
                pace_hir::Stmt::ExprStmt(expr, _) if capture_tail => {
                    tail_local = Some(self.build_expr(expr));
                }
                last_stmt => {
                    self.build_stmt(last_stmt);
                }
            }
        }
        (tail_local, is_inner_scope)
    }

    pub(super) fn pop_and_release_scope(&mut self, is_inner_scope: bool) {
        let (scope_locals, defers) = self.pop_scope_raw();
        if self.blocks[self.current_block.0 as usize]
            .terminator
            .is_none()
        {
            self.run_defer_blocks(defers);
        }
        if is_inner_scope
            && self.blocks[self.current_block.0 as usize]
                .terminator
                .is_none()
        {
            for l in scope_locals.into_iter().rev() {
                self.push_stmt(Statement::Release(Lvalue::Local(l)));
            }
        }
    }

    pub(super) fn build_stmt(&mut self, stmt: &pace_hir::Stmt) -> bool {
        let stmt_span = match stmt {
            pace_hir::Stmt::Let { span, .. }
            | pace_hir::Stmt::Var { span, .. }
            | pace_hir::Stmt::ExprStmt(_, span)
            | pace_hir::Stmt::Return(_, span)
            | pace_hir::Stmt::Break(span)
            | pace_hir::Stmt::Continue(span)
            | pace_hir::Stmt::Defer(_, span) => *span,
        };
        if stmt_span != pace_span::Span::DUMMY {
            self.push_stmt(Statement::Line(stmt_span));
        }
        match stmt {
            pace_hir::Stmt::Let { id, value, .. } => {
                let var_ty = self
                    .local_types
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| {
                        eprintln!("ICE: variable type missing in local_types for {:?}", id);
                        Ty::Any
                    });
                if let Some(val) = value {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(var_ty.clone());
                    let rval_local = self.build_expr(val);
                    self.current_expected_ty = prev;
                    let rval_local = self.coerce_if_any(rval_local, &var_ty);
                    let moved = self.try_elide_move_retain(rval_local, &var_ty);
                    let var_local = self.new_local(var_ty.clone());
                    self.hir_to_local.insert(*id, var_local);
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(var_local),
                        Rvalue::Use(rval_local),
                    ));
                    let fresh_boxed_opt =
                        Self::is_fresh_boxed_optional(&var_ty, &self.locals[rval_local.0 as usize]);
                    if self.has_rc_ownership(&var_ty) && !moved && !fresh_boxed_opt {
                        self.push_stmt(Statement::Retain(Lvalue::Local(var_local)));
                    }
                } else {
                    let var_local = self.new_local(var_ty.clone());
                    self.hir_to_local.insert(*id, var_local);
                }
            }
            pace_hir::Stmt::Var { id, value, .. } => {
                let var_ty = self
                    .local_types
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| {
                        eprintln!("ICE: variable type missing in local_types for {:?}", id);
                        Ty::Any
                    });
                let is_boxed = self.captured_vars_in_scope.contains(id);
                if let Some(val) = value {
                    let prev = self.current_expected_ty.take();
                    self.current_expected_ty = Some(var_ty.clone());
                    let rval_local = self.build_expr(val);
                    self.current_expected_ty = prev;
                    let rval_local = self.coerce_if_any(rval_local, &var_ty);
                    if is_boxed {
                        let store_local = if self.locals[rval_local.0 as usize] != var_ty {
                            let src_ty = self.locals[rval_local.0 as usize].clone();
                            let coerced = self.new_local(var_ty.clone());
                            self.push_stmt(Statement::Assign(
                                Lvalue::Local(coerced),
                                Rvalue::Use(rval_local),
                            ));
                            if !Self::is_fresh_boxed_optional(&var_ty, &src_ty) {
                                self.retain_if_rc(coerced);
                            }
                            if self.try_elide_move_retain(rval_local, &src_ty) {
                                self.push_stmt(Statement::Release(Lvalue::Local(rval_local)));
                            }
                            coerced
                        } else {
                            rval_local
                        };
                        let moved = self.try_elide_move_retain(store_local, &var_ty);
                        if self.is_owned_field_rc_ty(&var_ty) && !moved {
                            self.push_stmt(Statement::Retain(Lvalue::Local(store_local)));
                        }
                        let cell_local = self.new_box_cell_local();
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(cell_local),
                            Rvalue::BoxNew(store_local),
                        ));
                        self.boxed_var_cells.insert(*id, (cell_local, var_ty));
                    } else {
                        let moved = self.try_elide_move_retain(rval_local, &var_ty);
                        let var_local = self.new_local(var_ty.clone());
                        self.hir_to_local.insert(*id, var_local);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(var_local),
                            Rvalue::Use(rval_local),
                        ));
                        let fresh_boxed_opt = Self::is_fresh_boxed_optional(
                            &var_ty,
                            &self.locals[rval_local.0 as usize],
                        );
                        if self.has_rc_ownership(&var_ty) && !moved && !fresh_boxed_opt {
                            self.push_stmt(Statement::Retain(Lvalue::Local(var_local)));
                        }
                    }
                } else if is_boxed {
                    let init_local = self.new_local(var_ty.clone());
                    let cell_local = self.new_box_cell_local();
                    self.push_stmt(Statement::Assign(
                        Lvalue::Local(cell_local),
                        Rvalue::BoxNew(init_local),
                    ));
                    self.boxed_var_cells.insert(*id, (cell_local, var_ty));
                } else {
                    let var_local = self.new_local(var_ty.clone());
                    self.hir_to_local.insert(*id, var_local);
                }
            }
            pace_hir::Stmt::ExprStmt(expr, _) => {
                let prev = self.current_expected_ty.take();
                self.push_scope();
                self.build_expr(expr);
                self.pop_and_release_scope(true);
                self.current_expected_ty = prev;
            }
            pace_hir::Stmt::Return(expr, _) => {
                let local = match expr {
                    Some(e) => {
                        let prev = self.current_expected_ty.take();
                        if self.current_return_ty.is_some() {
                            self.current_expected_ty = self.current_return_ty.clone();
                        } else {
                            self.current_expected_ty = prev.clone();
                        }
                        let res = self.build_expr(e);
                        self.current_expected_ty = prev;
                        if let Some(ret_ty) = self.current_return_ty.clone() {
                            self.coerce_if_any(res, &ret_ty)
                        } else {
                            res
                        }
                    }
                    None => {
                        let temp = self.new_local(Ty::Int);
                        self.push_stmt(Statement::Assign(
                            Lvalue::Local(temp),
                            Rvalue::Constant(Constant::Int("0".to_string())),
                        ));
                        temp
                    }
                };
                let ret_local_ty = self.locals[local.0 as usize].clone();
                let has_active_defers = self.defer_stack.iter().any(|f| !f.is_empty());
                let ret_local = if has_active_defers && expr.is_some() {
                    let snap = self.new_local(ret_local_ty.clone());
                    self.push_stmt(Statement::Assign(Lvalue::Local(snap), Rvalue::Use(local)));
                    self.retain_if_rc(snap);
                    snap
                } else {
                    local
                };

                self.emit_defers_from(0);
                self.release_scopes_from(1, Some(ret_local));

                let current_bb = self.current_block.0 as usize;
                self.blocks[current_bb].terminator = Some(Terminator::Return(ret_local));
                return true;
            }
            pace_hir::Stmt::Break(_) => {
                if let Some(&(_, merge_bb, loop_scope_depth)) = self.loop_stack.last() {
                    self.emit_defers_from(loop_scope_depth);
                    self.release_scopes_from(loop_scope_depth, None);
                    let current_bb = self.current_block.0 as usize;
                    self.blocks[current_bb].terminator = Some(Terminator::Goto(merge_bb));
                    self.current_block = self.new_block();
                    return true;
                }
            }
            pace_hir::Stmt::Continue(_) => {
                if let Some(&(cond_bb, _, loop_scope_depth)) = self.loop_stack.last() {
                    self.emit_defers_from(loop_scope_depth);
                    self.release_scopes_from(loop_scope_depth, None);
                    let current_bb = self.current_block.0 as usize;
                    self.blocks[current_bb].terminator = Some(Terminator::Goto(cond_bb));
                    self.current_block = self.new_block();
                    return true;
                }
            }
            pace_hir::Stmt::Defer(block, _) => {
                if let Some(top) = self.defer_stack.last_mut() {
                    top.push(block.clone());
                }
            }
        }
        false
    }

    pub(super) fn emit_defers_from(&mut self, start_depth: usize) {
        let blocks: Vec<pace_hir::Block> = self
            .defer_stack
            .iter()
            .skip(start_depth)
            .rev()
            .flat_map(|frame| frame.iter().rev().cloned())
            .collect();
        for block in blocks {
            if self.blocks[self.current_block.0 as usize]
                .terminator
                .is_none()
            {
                self.build_block(&block);
            }
        }
    }

    pub(super) fn release_scopes_from(&mut self, start_depth: usize, skip_local: Option<Local>) {
        let to_release: Vec<Local> = self
            .scope_stack
            .iter()
            .skip(start_depth)
            .rev()
            .flat_map(|s| s.iter().rev().copied())
            .filter(|&l| Some(l) != skip_local)
            .collect();
        for l in to_release {
            self.push_stmt(Statement::Release(Lvalue::Local(l)));
        }
    }
}
