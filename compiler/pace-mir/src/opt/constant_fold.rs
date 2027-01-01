use crate::mir::{
    BasicBlock, Constant, Local, Lvalue, MirBody, MirProgram, Rvalue, Statement, Terminator,
};
use pace_ast::{BinaryOp, UnaryOp};
use pace_ty::Ty;
use std::collections::{HashMap, HashSet};

pub struct ConstantFolder;

impl Default for ConstantFolder {
    fn default() -> Self {
        Self::new()
    }
}

impl ConstantFolder {
    pub fn new() -> Self {
        Self
    }

    pub fn optimize_program(&mut self, program: &mut MirProgram) -> bool {
        let mut changed = false;
        for func in &mut program.functions {
            if self.optimize_body(&mut func.body) {
                changed = true;
            }
        }
        if self.optimize_body(&mut program.main_body) {
            changed = true;
        }
        changed
    }

    fn optimize_body(&mut self, body: &mut MirBody) -> bool {
        if body.blocks.is_empty() {
            return false;
        }
        let mut addr_taken: HashSet<Local> = HashSet::new();
        for block in &body.blocks {
            for stmt in &block.statements {
                if let Statement::Assign(_, Rvalue::AddrOf(l)) = stmt {
                    addr_taken.insert(*l);
                }
            }
        }
        let n = body.blocks.len();
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, block) in body.blocks.iter().enumerate() {
            if let Some(term) = &block.terminator {
                match term {
                    Terminator::Goto(t) if (t.0 as usize) < n => {
                        preds[t.0 as usize].push(i);
                    }
                    Terminator::Branch {
                        then_block,
                        else_block,
                        ..
                    } => {
                        if (then_block.0 as usize) < n {
                            preds[then_block.0 as usize].push(i);
                        }
                        if (else_block.0 as usize) < n && else_block != then_block {
                            preds[else_block.0 as usize].push(i);
                        }
                    }
                    _ => {}
                }
            }
        }

        let mut in_facts: Vec<Option<HashMap<Local, Constant>>> = vec![None; n];
        let mut out_facts: Vec<Option<HashMap<Local, Constant>>> = vec![None; n];
        in_facts[0] = Some(HashMap::new());

        let max_iters = n.saturating_mul(4).saturating_add(8);
        for _ in 0..max_iters {
            let mut df_changed = false;
            for i in 0..n {
                let entry = if i == 0 && preds[0].is_empty() {
                    Some(HashMap::new())
                } else {
                    Self::meet_predecessors(&preds[i], &out_facts, i == 0)
                };
                if entry != in_facts[i] {
                    in_facts[i] = entry.clone();
                    df_changed = true;
                }
                if let Some(ref map) = in_facts[i] {
                    let mut state = map.clone();
                    for stmt in &body.blocks[i].statements {
                        if let Statement::Assign(Lvalue::Local(local), rvalue) = stmt {
                            let is_prim = !addr_taken.contains(local)
                                && Self::is_foldable_local_ty(&body.locals, *local);
                            if is_prim {
                                let mut cloned = rvalue.clone();
                                self.fold_rvalue(&mut cloned, &state, &body.locals);
                                if let Rvalue::Constant(c) = &cloned {
                                    state.insert(*local, c.clone());
                                } else {
                                    state.remove(local);
                                }
                            } else {
                                state.remove(local);
                            }
                        }
                    }
                    let new_out = Some(state);
                    if new_out != out_facts[i] {
                        out_facts[i] = new_out;
                        df_changed = true;
                    }
                }
            }
            if !df_changed {
                break;
            }
        }

        let mut changed = false;
        for (i, block) in body.blocks.iter_mut().enumerate() {
            if let Some(entry_map) = in_facts[i].take()
                && self.optimize_block_with_env(block, entry_map, &body.locals, &addr_taken)
            {
                changed = true;
            }
        }
        changed
    }

    fn meet_predecessors(
        preds: &[usize],
        out_facts: &[Option<HashMap<Local, Constant>>],
        is_entry: bool,
    ) -> Option<HashMap<Local, Constant>> {
        let mut iter = preds.iter().filter_map(|&p| out_facts[p].as_ref());
        let Some(first) = iter.next() else {
            return if is_entry { Some(HashMap::new()) } else { None };
        };
        if is_entry {
            return Some(HashMap::new());
        }
        let mut merged = first.clone();
        for other in iter {
            merged.retain(|k, v| other.get(k) == Some(v));
        }
        Some(merged)
    }

    #[cfg(test)]
    fn optimize_block(&mut self, block: &mut BasicBlock) -> bool {
        self.optimize_block_with_env(block, HashMap::new(), &[], &HashSet::new())
    }

    fn is_foldable_local_ty(locals: &[Ty], local: Local) -> bool {
        if locals.is_empty() {
            return true;
        }
        matches!(
            locals.get(local.0 as usize),
            Some(Ty::Int | Ty::Float | Ty::Bool | Ty::String)
        )
    }

    fn optimize_block_with_env(
        &mut self,
        block: &mut BasicBlock,
        mut known_constants: HashMap<Local, Constant>,
        locals: &[Ty],
        addr_taken: &HashSet<Local>,
    ) -> bool {
        let mut changed = false;

        for stmt in &mut block.statements {
            if let Statement::Assign(Lvalue::Local(local), rvalue) = stmt {
                if !Self::is_foldable_local_ty(locals, *local) {
                    known_constants.remove(local);
                    continue;
                }
                if self.fold_rvalue(rvalue, &known_constants, locals) {
                    changed = true;
                }

                if !addr_taken.contains(local)
                    && let Rvalue::Constant(c) = rvalue
                {
                    known_constants.insert(*local, c.clone());
                } else {
                    known_constants.remove(local);
                }
            }
        }
        changed
    }

    fn fold_rvalue(
        &self,
        rvalue: &mut Rvalue,
        known_constants: &HashMap<Local, Constant>,
        locals: &[Ty],
    ) -> bool {
        match rvalue {
            Rvalue::Use(src) => {
                if let Some(c) = known_constants.get(src)
                    && !matches!(c, Constant::String(_))
                {
                    *rvalue = Rvalue::Constant(c.clone());
                    return true;
                }
            }
            Rvalue::UnaryOp(op, l) => {
                if let Some(c) = known_constants.get(l)
                    && let Some(folded) = self.eval_unary_op(op, c)
                {
                    *rvalue = Rvalue::Constant(folded);
                    return true;
                }
            }
            Rvalue::BinaryOp(op, l1, l2) => {
                if let (Some(c1), Some(c2)) = (known_constants.get(l1), known_constants.get(l2)) {
                    if let Some(folded) = self.eval_binary_op(op, c1, c2) {
                        *rvalue = Rvalue::Constant(folded);
                        return true;
                    }
                } else if let Some(c2) = known_constants.get(l2) {
                    if let Some(simplified) = self.simplify_binary_rhs(op, *l1, c2) {
                        *rvalue = simplified;
                        return true;
                    }
                } else if let Some(c1) = known_constants.get(l1) {
                    if let Some(simplified) = self.simplify_binary_lhs(op, c1, *l2) {
                        *rvalue = simplified;
                        return true;
                    }
                } else if l1 == l2 {
                    let ty = locals.get(l1.0 as usize);
                    if matches!(ty, Some(Ty::Int | Ty::Bool)) {
                        match op {
                            BinaryOp::EqEq => {
                                *rvalue = Rvalue::Constant(Constant::Bool(true));
                                return true;
                            }
                            BinaryOp::NotEq => {
                                *rvalue = Rvalue::Constant(Constant::Bool(false));
                                return true;
                            }
                            BinaryOp::Sub if matches!(ty, Some(Ty::Int)) => {
                                *rvalue = Rvalue::Constant(Constant::Int("0".to_string()));
                                return true;
                            }
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
        false
    }

    fn simplify_binary_rhs(&self, op: &BinaryOp, lhs: Local, rhs: &Constant) -> Option<Rvalue> {
        match rhs {
            Constant::Int(s) => match s.parse::<i64>().ok()? {
                0 => match op {
                    BinaryOp::Add | BinaryOp::Sub => Some(Rvalue::Use(lhs)),
                    BinaryOp::Mul => Some(Rvalue::Constant(Constant::Int("0".to_string()))),
                    _ => None,
                },
                1 => match op {
                    BinaryOp::Mul | BinaryOp::Div => Some(Rvalue::Use(lhs)),
                    _ => None,
                },
                _ => None,
            },
            Constant::Bool(b) => match (op, *b) {
                (BinaryOp::And, true) | (BinaryOp::Or, false) => Some(Rvalue::Use(lhs)),
                (BinaryOp::And, false) => Some(Rvalue::Constant(Constant::Bool(false))),
                (BinaryOp::Or, true) => Some(Rvalue::Constant(Constant::Bool(true))),
                _ => None,
            },
            _ => None,
        }
    }

    fn simplify_binary_lhs(&self, op: &BinaryOp, lhs: &Constant, rhs: Local) -> Option<Rvalue> {
        match lhs {
            Constant::Int(s) => match s.parse::<i64>().ok()? {
                0 => match op {
                    BinaryOp::Add => Some(Rvalue::Use(rhs)),
                    BinaryOp::Mul => Some(Rvalue::Constant(Constant::Int("0".to_string()))),
                    _ => None,
                },
                1 => match op {
                    BinaryOp::Mul => Some(Rvalue::Use(rhs)),
                    _ => None,
                },
                _ => None,
            },
            Constant::Bool(b) => match (op, *b) {
                (BinaryOp::And, true) | (BinaryOp::Or, false) => Some(Rvalue::Use(rhs)),
                (BinaryOp::And, false) => Some(Rvalue::Constant(Constant::Bool(false))),
                (BinaryOp::Or, true) => Some(Rvalue::Constant(Constant::Bool(true))),
                _ => None,
            },
            _ => None,
        }
    }

    fn eval_unary_op(&self, op: &UnaryOp, c: &Constant) -> Option<Constant> {
        match (op, c) {
            (UnaryOp::Neg, Constant::Int(s)) => s
                .parse::<i64>()
                .ok()?
                .checked_neg()
                .map(|r| Constant::Int(r.to_string())),
            (UnaryOp::Neg, Constant::Float(s)) => {
                let v = -s.parse::<f64>().ok()?;
                v.is_finite().then(|| Constant::Float(format!("{:?}", v)))
            }
            (UnaryOp::Not, Constant::Bool(b)) => Some(Constant::Bool(!b)),
            _ => None,
        }
    }

    fn eval_binary_op(&self, op: &BinaryOp, c1: &Constant, c2: &Constant) -> Option<Constant> {
        match (c1, c2) {
            (Constant::Int(i1), Constant::Int(i2)) => {
                if let (Ok(v1), Ok(v2)) = (i1.parse::<i64>(), i2.parse::<i64>()) {
                    match op {
                        BinaryOp::Add => v1.checked_add(v2).map(|r| Constant::Int(r.to_string())),
                        BinaryOp::Sub => v1.checked_sub(v2).map(|r| Constant::Int(r.to_string())),
                        BinaryOp::Mul => v1.checked_mul(v2).map(|r| Constant::Int(r.to_string())),
                        BinaryOp::Div if v2 != 0 => {
                            v1.checked_div(v2).map(|r| Constant::Int(r.to_string()))
                        }
                        BinaryOp::Mod if v2 != 0 => {
                            v1.checked_rem(v2).map(|r| Constant::Int(r.to_string()))
                        }
                        BinaryOp::BitAnd => Some(Constant::Int((v1 & v2).to_string())),
                        BinaryOp::BitOr => Some(Constant::Int((v1 | v2).to_string())),
                        BinaryOp::BitXor => Some(Constant::Int((v1 ^ v2).to_string())),
                        BinaryOp::Shl if (0..64).contains(&v2) => Some(Constant::Int(
                            (((v1 as u64) << (v2 as u32)) as i64).to_string(),
                        )),
                        BinaryOp::Shr if (0..64).contains(&v2) => {
                            Some(Constant::Int((v1 >> (v2 as u32)).to_string()))
                        }
                        BinaryOp::EqEq => Some(Constant::Bool(v1 == v2)),
                        BinaryOp::NotEq => Some(Constant::Bool(v1 != v2)),
                        BinaryOp::Lt => Some(Constant::Bool(v1 < v2)),
                        BinaryOp::LtEq => Some(Constant::Bool(v1 <= v2)),
                        BinaryOp::Gt => Some(Constant::Bool(v1 > v2)),
                        BinaryOp::GtEq => Some(Constant::Bool(v1 >= v2)),
                        _ => None,
                    }
                } else {
                    None
                }
            }
            (Constant::Float(f1), Constant::Float(f2)) => {
                let (Ok(v1), Ok(v2)) = (f1.parse::<f64>(), f2.parse::<f64>()) else {
                    return None;
                };
                let fmt_f = |r: f64| r.is_finite().then(|| Constant::Float(format!("{:?}", r)));
                match op {
                    BinaryOp::Add => fmt_f(v1 + v2),
                    BinaryOp::Sub => fmt_f(v1 - v2),
                    BinaryOp::Mul => fmt_f(v1 * v2),
                    BinaryOp::Div if v2 != 0.0 => fmt_f(v1 / v2),
                    BinaryOp::EqEq => Some(Constant::Bool(v1 == v2)),
                    BinaryOp::NotEq => Some(Constant::Bool(v1 != v2)),
                    BinaryOp::Lt => Some(Constant::Bool(v1 < v2)),
                    BinaryOp::LtEq => Some(Constant::Bool(v1 <= v2)),
                    BinaryOp::Gt => Some(Constant::Bool(v1 > v2)),
                    BinaryOp::GtEq => Some(Constant::Bool(v1 >= v2)),
                    _ => None,
                }
            }
            (Constant::Bool(b1), Constant::Bool(b2)) => match op {
                BinaryOp::And => Some(Constant::Bool(*b1 && *b2)),
                BinaryOp::Or => Some(Constant::Bool(*b1 || *b2)),
                BinaryOp::EqEq => Some(Constant::Bool(*b1 == *b2)),
                BinaryOp::NotEq => Some(Constant::Bool(*b1 != *b2)),
                _ => None,
            },
            (Constant::String(s1), Constant::String(s2)) => {
                fn unquote(s: &str) -> (&str, bool) {
                    s.strip_prefix('"')
                        .and_then(|inner| inner.strip_suffix('"'))
                        .map(|inner| (inner, true))
                        .unwrap_or((s, false))
                }
                let (u1, q1) = unquote(s1);
                let (u2, q2) = unquote(s2);
                match op {
                    BinaryOp::EqEq => Some(Constant::Bool(u1 == u2)),
                    BinaryOp::NotEq => Some(Constant::Bool(u1 != u2)),
                    BinaryOp::Add if u1.len() + u2.len() <= 256 => {
                        if q1 || q2 {
                            Some(Constant::String(format!("\"{}{}\"", u1, u2)))
                        } else {
                            Some(Constant::String(format!("{}{}", u1, u2)))
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mir::Terminator;

    #[test]
    fn test_constant_folding_add() {
        let mut block = BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Int("5".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::Int("3".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BinaryOp(BinaryOp::Add, Local(0), Local(1)),
                ),
            ],
            terminator: Some(Terminator::Return(Local(2))),
        };

        let mut folder = ConstantFolder::new();
        folder.optimize_block(&mut block);

        match &block.statements[2] {
            Statement::Assign(_, Rvalue::Constant(Constant::Int(val))) => {
                assert_eq!(val, "8");
            }
            _ => panic!("Expected folded constant!"),
        }
    }

    #[test]
    fn test_constant_folding_bool() {
        let mut block = BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Bool(true)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::Bool(false)),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BinaryOp(BinaryOp::And, Local(0), Local(1)),
                ),
            ],
            terminator: Some(Terminator::Return(Local(2))),
        };

        let mut folder = ConstantFolder::new();
        folder.optimize_block(&mut block);

        match &block.statements[2] {
            Statement::Assign(_, Rvalue::Constant(Constant::Bool(val))) => {
                assert!(!(*val));
            }
            _ => panic!("Expected folded constant bool!"),
        }
    }

    #[test]
    fn test_constant_folding_mod() {
        let mut block = BasicBlock {
            statements: vec![
                Statement::Assign(
                    Lvalue::Local(Local(0)),
                    Rvalue::Constant(Constant::Int("10".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(1)),
                    Rvalue::Constant(Constant::Int("3".to_string())),
                ),
                Statement::Assign(
                    Lvalue::Local(Local(2)),
                    Rvalue::BinaryOp(BinaryOp::Mod, Local(0), Local(1)),
                ),
            ],
            terminator: Some(Terminator::Return(Local(2))),
        };

        let mut folder = ConstantFolder::new();
        folder.optimize_block(&mut block);

        match &block.statements[2] {
            Statement::Assign(_, Rvalue::Constant(Constant::Int(val))) => {
                assert_eq!(val, "1");
            }
            _ => panic!("Expected folded constant!"),
        }
    }

    #[test]
    fn test_constant_folding_overflow_no_panic() {
        let folder = ConstantFolder::new();
        assert_eq!(
            folder.eval_binary_op(
                &BinaryOp::Add,
                &Constant::Int(i64::MAX.to_string()),
                &Constant::Int("1".to_string()),
            ),
            None
        );
        assert_eq!(
            folder.eval_binary_op(
                &BinaryOp::Div,
                &Constant::Int(i64::MIN.to_string()),
                &Constant::Int("-1".to_string()),
            ),
            None
        );
        assert_eq!(
            folder.eval_binary_op(
                &BinaryOp::Mod,
                &Constant::Int(i64::MIN.to_string()),
                &Constant::Int("-1".to_string()),
            ),
            None
        );
    }

    #[test]
    fn test_folds_use_unary_float_string_algebraic_and_cross_block() {
        use crate::mir::{BasicBlockId, MirFunction};
        let mut prog = MirProgram {
            extern_functions: vec![],
            link_libs: vec![],
            extern_consts: vec![],
            functions: vec![MirFunction {
                name: "f".to_string(),
                params: vec![Local(0), Local(1)],
                return_type: Ty::Int,
                is_async: false,
                is_actor_method: false,
                is_inline: false,
                env_layout: None,
                body: MirBody {
                    locals: vec![
                        Ty::Bool,   // 0: param cond
                        Ty::Int,    // 1: param x
                        Ty::Int,    // 2: const 0
                        Ty::Int,    // 3: x + 0 -> Use(1)
                        Ty::Float,  // 4: 1.5
                        Ty::Float,  // 5: -1.5
                        Ty::String, // 6: "hi"
                        Ty::String, // 7: "!"
                        Ty::String, // 8: "hi!"
                        Ty::Int,    // 9: cross-block const 42
                        Ty::Int,    // 10: Use(9) -> const 42
                    ],
                    blocks: vec![
                        BasicBlock {
                            statements: vec![
                                Statement::Assign(
                                    Lvalue::Local(Local(2)),
                                    Rvalue::Constant(Constant::Int("0".to_string())),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(3)),
                                    Rvalue::BinaryOp(BinaryOp::Add, Local(1), Local(2)),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(4)),
                                    Rvalue::Constant(Constant::Float("1.5".to_string())),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(5)),
                                    Rvalue::UnaryOp(UnaryOp::Neg, Local(4)),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(6)),
                                    Rvalue::Constant(Constant::String("hi".to_string())),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(7)),
                                    Rvalue::Constant(Constant::String("!".to_string())),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(8)),
                                    Rvalue::BinaryOp(BinaryOp::Add, Local(6), Local(7)),
                                ),
                                Statement::Assign(
                                    Lvalue::Local(Local(9)),
                                    Rvalue::Constant(Constant::Int("42".to_string())),
                                ),
                            ],
                            terminator: Some(Terminator::Branch {
                                cond: Local(0),
                                then_block: BasicBlockId(1),
                                else_block: BasicBlockId(2),
                            }),
                        },
                        BasicBlock {
                            statements: vec![],
                            terminator: Some(Terminator::Goto(BasicBlockId(3))),
                        },
                        BasicBlock {
                            statements: vec![],
                            terminator: Some(Terminator::Goto(BasicBlockId(3))),
                        },
                        BasicBlock {
                            statements: vec![Statement::Assign(
                                Lvalue::Local(Local(10)),
                                Rvalue::Use(Local(9)),
                            )],
                            terminator: Some(Terminator::Return(Local(10))),
                        },
                    ],
                },
            }],
            main_body: MirBody {
                blocks: vec![],
                locals: vec![],
            },
            struct_defs: HashMap::new(),
            class_defs: HashMap::new(),
            actor_defs: Default::default(),
            class_parents: Default::default(),
            class_vtables: HashMap::new(),
            trait_vtables: HashMap::new(),
            trait_impls: Vec::new(),
            enum_defs: HashMap::new(),
            type_layouts: Default::default(),
            global_vars: vec![],
            function_modules: std::collections::HashMap::new(),
            function_spans: std::collections::HashMap::new(),
            thread_local_locals: std::collections::HashMap::new(),
        };

        assert!(ConstantFolder::new().optimize_program(&mut prog));
        let b0 = &prog.functions[0].body.blocks[0];
        assert!(matches!(
            b0.statements[1],
            Statement::Assign(_, Rvalue::Use(Local(1)))
        ));
        assert!(matches!(
            &b0.statements[3],
            Statement::Assign(_, Rvalue::Constant(Constant::Float(s))) if s == "-1.5"
        ));
        assert!(matches!(
            &b0.statements[6],
            Statement::Assign(_, Rvalue::Constant(Constant::String(s))) if s == "hi!"
        ));
        let b3 = &prog.functions[0].body.blocks[3];
        assert!(matches!(
            &b3.statements[0],
            Statement::Assign(_, Rvalue::Constant(Constant::Int(s))) if s == "42"
        ));
    }

    #[test]
    fn test_constant_folding_quoted_strings() {
        let folder = ConstantFolder::new();
        let hi = Constant::String("\"hi\"".to_string());
        let bang = Constant::String("\"!\"".to_string());
        let hi2 = Constant::String("\"hi\"".to_string());

        assert_eq!(
            folder.eval_binary_op(&BinaryOp::Add, &hi, &bang),
            Some(Constant::String("\"hi!\"".to_string()))
        );
        assert_eq!(
            folder.eval_binary_op(&BinaryOp::EqEq, &hi, &hi2),
            Some(Constant::Bool(true))
        );
        assert_eq!(
            folder.eval_binary_op(&BinaryOp::NotEq, &hi, &bang),
            Some(Constant::Bool(true))
        );
    }
}
