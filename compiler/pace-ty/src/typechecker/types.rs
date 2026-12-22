use crate::ty::Ty;

use super::TypeChecker;

type GenericParamSpec = (
    pace_span::Symbol,
    Vec<pace_ast::Type>,
    Option<pace_ast::Type>,
);

struct AliasExpandCtx<'a> {
    display_name: &'a str,
    mangled_name: &'a str,
    generic_params: Option<&'a [GenericParamSpec]>,
    target_ty: &'a pace_ast::Type,
    def_mod: &'a str,
    args: &'a [pace_ast::Type],
    curr_mod: Option<&'a str>,
}

impl TypeChecker {
    pub(super) fn is_assignable(&self, target: &Ty, source: &Ty) -> bool {
        if target == source || *source == Ty::Never {
            return true;
        }
        if *target == Ty::Any {
            return true;
        }
        if (target.is_int() && *source == Ty::Int) || (*target == Ty::Int && source.is_int()) {
            return true;
        }
        if matches!(
            (target, source),
            (Ty::Float32, Ty::Float) | (Ty::Float, Ty::Float32)
        ) {
            return true;
        }
        if let (Ty::Ptr(t_inner), Ty::Ptr(_)) = (target, source)
            && **t_inner == Ty::Void
        {
            return true;
        }
        if let (Ty::Weak(t_inner), Ty::Weak(s_inner)) = (target, source) {
            return self.is_assignable(t_inner, s_inner);
        }
        if let Ty::Weak(_) = target
            && matches!(source, Ty::Optional(s_inner) if **s_inner == Ty::Void)
        {
            return true;
        }
        if let (Ty::Result(ok_t, err_t), Ty::Result(ok_s, err_s)) = (target, source) {
            return self.is_assignable(ok_t, ok_s) && self.is_assignable(err_t, err_s);
        }
        if let Ty::Optional(inner) = target {
            if self.is_assignable(inner, source) {
                return true;
            }
            if matches!(source, Ty::Optional(s_inner) if **s_inner == Ty::Void) {
                return true;
            }
        }
        if let (Ty::Class(target_id), Ty::Class(source_id)) = (target, source) {
            let mut curr = self.class_parents.get(source_id).copied();
            while let Some(pid) = curr {
                if pid == *target_id {
                    return true;
                }
                curr = self.class_parents.get(&pid).copied();
            }
        }
        if let Ty::DynTrait(trait_id) = target {
            if let Some(type_id) = match source {
                Ty::Struct(id) | Ty::Class(id) | Ty::Actor(id) | Ty::Enum(id) => Some(*id),
                _ => None,
            } && self
                .type_trait_ids
                .get(&type_id)
                .is_some_and(|traits| traits.contains(trait_id))
            {
                return true;
            }
            if let Some(trait_mangled) = self.trait_id_to_name.get(trait_id) {
                let matches_ext = self.extensions.iter().any(|ext| {
                    ext.resolved_target_ty.as_ref() == Some(source)
                        && ext.with_traits.iter().any(|tname| {
                            let resolved = self
                                .module_scopes
                                .get(&ext.module_name)
                                .and_then(|s| s.visible_symbols.get(tname))
                                .unwrap_or(tname);
                            resolved == trait_mangled || tname == trait_mangled
                        })
                });
                if matches_ext {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn unify_types(&self, a: &Ty, b: &Ty) -> Option<Ty> {
        if a == b {
            return Some(a.clone());
        }
        if *a == Ty::Never {
            return Some(b.clone());
        }
        if *b == Ty::Never {
            return Some(a.clone());
        }
        if *a == Ty::Any || *b == Ty::Any {
            return Some(Ty::Any);
        }
        if matches!(a, Ty::Optional(inner) if **inner == Ty::Void) {
            return Some(match b {
                Ty::Optional(_) => b.clone(),
                other => Ty::Optional(Box::new(other.clone())),
            });
        }
        if matches!(b, Ty::Optional(inner) if **inner == Ty::Void) {
            return Some(match a {
                Ty::Optional(_) => a.clone(),
                other => Ty::Optional(Box::new(other.clone())),
            });
        }
        if let (Ty::Result(ok_a, err_a), Ty::Result(ok_b, err_b)) = (a, b)
            && let (Some(ok), Some(err)) =
                (self.unify_types(ok_a, ok_b), self.unify_types(err_a, err_b))
        {
            return Some(Ty::Result(Box::new(ok), Box::new(err)));
        }
        if self.is_assignable(a, b) {
            return Some(a.clone());
        }
        if self.is_assignable(b, a) {
            return Some(b.clone());
        }
        None
    }

    pub(crate) fn validate_hashable_collection_key(
        &self,
        ty: &Ty,
        container: &str,
    ) -> Result<(), String> {
        if matches!(ty, Ty::Int | Ty::Float | Ty::String | Ty::Bool) {
            return Ok(());
        }
        if let Ty::Struct(sid) = ty
            && let Some(name) = self.resolved_global_names.get(sid)
            && name.contains("__Tuple_")
            && let Some(fields) = self.struct_defs.get(sid)
        {
            for f in fields {
                self.validate_hashable_collection_key(&f.ty, container)?;
            }
            return Ok(());
        }
        Err(format!(
            "{} key/element type '{}' is not hashable (expected int, float, string, bool, or tuple of hashable types)",
            container,
            self.display_ty(ty)
        ))
    }

    pub(crate) fn validate_list_comparable_elem(
        &self,
        ty: &Ty,
        method: &str,
    ) -> Result<(), String> {
        if matches!(
            ty,
            Ty::Int
                | Ty::Float
                | Ty::String
                | Ty::Bool
                | Ty::Class(_)
                | Ty::List(_)
                | Ty::Map(_, _)
                | Ty::Set(_)
                | Ty::StringBuilder
                | Ty::Bytes
                | Ty::Closure(_, _)
        ) || matches!(ty, Ty::Optional(inner) if matches!(**inner, Ty::Int | Ty::Float | Ty::Bool))
        {
            Ok(())
        } else {
            Err(format!(
                "List.{}() does not support element type '{}'",
                method,
                self.display_ty(ty)
            ))
        }
    }

    pub fn get_type(&self, ast_ty: &pace_ast::Type) -> Result<Ty, String> {
        self.get_type_with_context(
            ast_ty,
            self.current_module.as_deref(),
            &std::collections::HashMap::new(),
            &mut Vec::new(),
        )
    }

    pub fn get_type_in_module(
        &self,
        module: &str,
        ast_ty: &pace_ast::Type,
    ) -> Result<Ty, String> {
        self.get_type_with_context(
            ast_ty,
            Some(module),
            &std::collections::HashMap::new(),
            &mut Vec::new(),
        )
    }

    fn get_type_with_context(
        &self,
        ast_ty: &pace_ast::Type,
        curr_mod: Option<&str>,
        subst: &std::collections::HashMap<String, Ty>,
        visited: &mut Vec<String>,
    ) -> Result<Ty, String> {
        match ast_ty {
            pace_ast::Type::Named(id) => {
                if let Some(param_ty) = subst.get(id.name.as_str()) {
                    return Ok(param_ty.clone());
                }
                match id.name.as_str() {
                    "Int" | "int" => Ok(Ty::Int),
                    "Float" | "float" | "f64" | "float64" => Ok(Ty::Float),
                    "f32" | "float32" => Ok(Ty::Float32),
                    "String" | "string" => Ok(Ty::String),
                    "StringBuilder" => Ok(Ty::StringBuilder),
                    "Bytes" => Ok(Ty::Bytes),
                    "CStr" => Ok(Ty::CStr),
                    "i8" | "int8" | "c_char" => Ok(Ty::Int8),
                    "i16" | "int16" | "c_short" => Ok(Ty::Int16),
                    "i32" | "int32" | "c_int" => Ok(Ty::Int32),
                    "i64" | "int64" | "c_ssize" => Ok(Ty::Int64),
                    "uint8" | "u8" => Ok(Ty::UInt8),
                    "uint16" | "u16" | "c_ushort" => Ok(Ty::UInt16),
                    "uint32" | "u32" | "c_uint" => Ok(Ty::UInt32),
                    "uint64" | "u64" | "c_size" => Ok(Ty::UInt64),
                    "Ptr" => Ok(Ty::Ptr(Box::new(Ty::Void))),
                    "Bool" | "bool" => Ok(Ty::Bool),
                    "Unit" | "Void" | "void" => Ok(Ty::Void),
                    "Never" => Ok(Ty::Never),
                    "Any" => Ok(Ty::Any),
                    other => {
                        let mangled = self
                            .resolve_named_mangled_in(other, curr_mod)
                            .unwrap_or_else(|_| other.to_string());
                        if let Some((generic_params, target_ty, def_mod)) =
                            self.type_aliases.get(&mangled).or_else(|| {
                                self.type_aliases
                                    .iter()
                                    .find(|(k, _)| k.ends_with(&format!("_{}", other)))
                                    .map(|(_, v)| v)
                            })
                        {
                            return self.expand_type_alias_readonly(
                                &AliasExpandCtx {
                                    display_name: other,
                                    mangled_name: &mangled,
                                    generic_params: generic_params.as_deref(),
                                    target_ty,
                                    def_mod,
                                    args: &[],
                                    curr_mod,
                                },
                                subst,
                                visited,
                            );
                        }
                        if let Some(&(hir_id, kind)) = self
                            .named_types
                            .get(&mangled)
                            .or_else(|| self.named_types.get(other))
                        {
                            if kind == 1 {
                                return Ok(Ty::Class(hir_id));
                            } else if kind == 0 {
                                return Ok(Ty::Struct(hir_id));
                            } else if kind == 3 {
                                return Ok(Ty::Actor(hir_id));
                            } else {
                                return Ok(Ty::Enum(hir_id));
                            }
                        }
                        Err(format!("Unknown type: {}", other))
                    }
                }
            }
            pace_ast::Type::Generic(base, args, _) => {
                if let pace_ast::Type::Named(id) = &**base {
                    if id.name.as_str() == "Future" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        return Ok(Ty::Future(Box::new(inner)));
                    }
                    if id.name.as_str() == "Weak" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        if !Self::is_strong_rc_ty(&inner) {
                            return Err(format!(
                                "Weak<T> requires a reference-counted type, found '{}'",
                                self.display_ty(&inner)
                            ));
                        }
                        return Ok(Ty::Weak(Box::new(inner)));
                    }
                    if id.name.as_str() == "Option" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        return Ok(Ty::Optional(Box::new(inner)));
                    }
                    if id.name.as_str() == "Result" && args.len() == 2 {
                        let ok = self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        let err = self.get_type_with_context(&args[1], curr_mod, subst, visited)?;
                        return Ok(Ty::Result(Box::new(ok), Box::new(err)));
                    }
                    if id.name.as_str() == "List" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        return Ok(Ty::List(Box::new(inner)));
                    }
                    if id.name.as_str() == "Map" && args.len() == 2 {
                        let k = self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        let v = self.get_type_with_context(&args[1], curr_mod, subst, visited)?;
                        self.validate_hashable_collection_key(&k, "Map")?;
                        return Ok(Ty::Map(Box::new(k), Box::new(v)));
                    }
                    if id.name.as_str() == "Set" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        self.validate_hashable_collection_key(&inner, "Set")?;
                        return Ok(Ty::Set(Box::new(inner)));
                    }
                    if id.name.as_str() == "Ptr" && args.len() == 1 {
                        let inner =
                            self.get_type_with_context(&args[0], curr_mod, subst, visited)?;
                        return Ok(Ty::Ptr(Box::new(inner)));
                    }
                    let mangled = self
                        .resolve_named_mangled_in(id.name.as_str(), curr_mod)
                        .unwrap_or_else(|_| id.name.to_string());
                    if let Some((generic_params, target_ty, def_mod)) =
                        self.type_aliases.get(&mangled).or_else(|| {
                            self.type_aliases
                                .iter()
                                .find(|(k, _)| k.ends_with(&format!("_{}", id.name)))
                                .map(|(_, v)| v)
                        })
                    {
                        return self.expand_type_alias_readonly(
                            &AliasExpandCtx {
                                display_name: id.name.as_str(),
                                mangled_name: &mangled,
                                generic_params: generic_params.as_deref(),
                                target_ty,
                                def_mod,
                                args,
                                curr_mod,
                            },
                            subst,
                            visited,
                        );
                    }
                    let mut final_args = Vec::new();
                    if let Some(template) = self
                        .generic_templates
                        .get(&mangled)
                        .or_else(|| self.generic_templates.get(&id.name.to_string()))
                    {
                        let generic_params = match template {
                            pace_hir::Decl::Struct { generic_params, .. } => {
                                generic_params.clone().unwrap_or_default()
                            }
                            pace_hir::Decl::Class { generic_params, .. }
                            | pace_hir::Decl::Actor { generic_params, .. } => {
                                generic_params.clone().unwrap_or_default()
                            }
                            pace_hir::Decl::Enum { generic_params, .. } => {
                                generic_params.clone().unwrap_or_default()
                            }
                            pace_hir::Decl::Function { generic_params, .. } => {
                                generic_params.clone().unwrap_or_default()
                            }
                            _ => vec![],
                        };
                        for (i, (_, _, default_ty)) in generic_params.iter().enumerate() {
                            if i < args.len() {
                                final_args.push(args[i].clone());
                            } else if let Some(def_ty) = default_ty {
                                final_args.push(def_ty.clone());
                            }
                        }
                    } else {
                        final_args = args.clone();
                    }

                    let mut mono_name = if self.generic_templates.contains_key(&mangled) {
                        mangled
                    } else {
                        id.name.to_string()
                    };
                    for arg in final_args {
                        let arg_ty = self.get_type_with_context(&arg, curr_mod, subst, visited)?;
                        mono_name.push_str(
                            &format!("_{:?}", arg_ty)
                                .replace(" ", "")
                                .replace(",", "_")
                                .replace("(", "_")
                                .replace(")", "_")
                                .replace(":", "_"),
                        );
                    }
                    if let Some(&(hir_id, kind)) = self.named_types.get(&mono_name) {
                        if kind == 1 {
                            return Ok(Ty::Class(hir_id));
                        } else if kind == 0 {
                            return Ok(Ty::Struct(hir_id));
                        } else if kind == 3 {
                            return Ok(Ty::Actor(hir_id));
                        } else {
                            return Ok(Ty::Enum(hir_id));
                        }
                    }
                    Err(format!("Generic instantiation not found: {}", mono_name))
                } else {
                    Err("Complex generic base types not supported".to_string())
                }
            }
            pace_ast::Type::Optional(inner_ty, _) => {
                let inner = self.get_type_with_context(inner_ty, curr_mod, subst, visited)?;
                Ok(Ty::Optional(Box::new(inner)))
            }
            pace_ast::Type::Closure(params, ret, _) => {
                let mut param_tys = Vec::new();
                for p in params {
                    param_tys.push(self.get_type_with_context(p, curr_mod, subst, visited)?);
                }
                let ret_ty = self.get_type_with_context(ret, curr_mod, subst, visited)?;
                Ok(Ty::Closure(param_tys, Box::new(ret_ty)))
            }
            pace_ast::Type::Tuple(elems, _) => {
                let mut elem_tys = Vec::with_capacity(elems.len());
                for e in elems {
                    elem_tys.push(self.get_type_with_context(e, curr_mod, subst, visited)?);
                }
                let sig = Self::tuple_sig(&elem_tys);
                if let Some(&id) = self.tuple_structs.get(&sig) {
                    Ok(Ty::Struct(id))
                } else {
                    Err(format!("Tuple type not yet registered: {}", sig))
                }
            }
            pace_ast::Type::Array(elem, len, _) => {
                let elem_ty = self.get_type_with_context(elem, curr_mod, subst, visited)?;
                Ok(Ty::Array(Box::new(elem_ty), *len))
            }
            pace_ast::Type::DynTrait(inner, _) => {
                let trait_id = self.resolve_trait_hir_id(inner, curr_mod)?;
                Ok(Ty::DynTrait(trait_id))
            }
        }
    }

    pub(super) fn resolve_trait_hir_id(
        &self,
        inner: &pace_ast::Type,
        curr_mod: Option<&str>,
    ) -> Result<pace_hir::HirId, String> {
        let name = match inner {
            pace_ast::Type::Named(ident) => ident.name.as_str(),
            _ => return Err("Expected trait name after 'dyn'".to_string()),
        };
        if let Some(m) = curr_mod {
            self.mark_import_symbol_used(m, name);
        }
        let resolved = curr_mod
            .and_then(|m| self.module_scopes.get(m))
            .and_then(|s| s.visible_symbols.get(name))
            .map(|s| s.as_str())
            .unwrap_or(name);
        if let Some(pace_hir::Decl::Trait { id, .. }) = self
            .trait_defs
            .get(resolved)
            .or_else(|| self.trait_defs.get(name))
        {
            Ok(*id)
        } else {
            Err(format!("Unknown trait '{}' in 'dyn {}'", name, name))
        }
    }

    fn expand_type_alias_readonly(
        &self,
        ctx: &AliasExpandCtx<'_>,
        subst: &std::collections::HashMap<String, Ty>,
        visited: &mut Vec<String>,
    ) -> Result<Ty, String> {
        let AliasExpandCtx {
            display_name,
            mangled_name,
            generic_params,
            target_ty,
            def_mod,
            args,
            curr_mod,
        } = *ctx;
        if visited.iter().any(|a| a == mangled_name) {
            return Err(format!("Cyclic type alias '{}'", display_name));
        }

        let resolved_args: Vec<Ty> = args
            .iter()
            .map(|arg| self.get_type_with_context(arg, curr_mod, subst, visited))
            .collect::<Result<_, _>>()?;

        let params = generic_params.unwrap_or(&[]);
        if params.is_empty() && !resolved_args.is_empty() {
            return Err(format!(
                "Type alias '{}' does not take generic arguments",
                display_name
            ));
        }
        if resolved_args.len() > params.len() {
            return Err(format!(
                "Type alias '{}' expects at most {} generic argument(s), got {}",
                display_name,
                params.len(),
                resolved_args.len()
            ));
        }

        visited.push(mangled_name.to_string());
        let mut new_subst = std::collections::HashMap::new();
        let res = (|| {
            for (i, (param_sym, _, default_ty)) in params.iter().enumerate() {
                let arg_ty = if i < resolved_args.len() {
                    resolved_args[i].clone()
                } else if let Some(def) = default_ty {
                    self.get_type_with_context(def, Some(def_mod), &new_subst, visited)?
                } else {
                    return Err(format!(
                        "Type alias '{}' requires generic argument for '{}'",
                        display_name, param_sym
                    ));
                };
                new_subst.insert(param_sym.to_string(), arg_ty);
            }
            self.get_type_with_context(target_ty, Some(def_mod), &new_subst, visited)
        })();
        visited.pop();
        res
    }

    pub(super) fn resolve_named_mangled(&self, name: &str) -> Result<String, String> {
        self.resolve_named_mangled_in(name, self.current_module.as_deref())
    }

    fn resolve_named_mangled_in(
        &self,
        name: &str,
        curr_mod: Option<&str>,
    ) -> Result<String, String> {
        if let Some((alias, member)) = name.split_once('.') {
            let curr = curr_mod.ok_or_else(|| format!("Unknown type: {}", name))?;
            let scope = self
                .module_scopes
                .get(curr)
                .ok_or_else(|| format!("Unknown type: {}", name))?;
            let (target_module, alias_filter) = scope
                .aliases
                .get(alias)
                .ok_or_else(|| format!("Unknown module alias '{}' in type '{}'", alias, name))?;
            self.mark_import_alias_used(curr, alias);
            let (allowed_by_filter, resolved_member) = match alias_filter {
                None | Some(pace_hir::ImportFilter::Wildcard) => (true, member),
                Some(pace_hir::ImportFilter::Named(items)) => {
                    if let Some(found) = items
                        .iter()
                        .find(|i| i.alias.unwrap_or(i.name).as_str() == member)
                    {
                        (true, found.name.as_str())
                    } else {
                        (false, member)
                    }
                }
            };
            if !allowed_by_filter {
                return Err(format!(
                    "Symbol '{}' is not included in import filter on alias '{}'",
                    member, alias
                ));
            }
            let target_scope = self
                .module_scopes
                .get(target_module)
                .ok_or_else(|| format!("Unknown type: {}", name))?;
            if target_scope.private_symbols.contains(resolved_member) {
                return Err(format!(
                    "Symbol '{}' is private in module '{}'",
                    resolved_member, target_module
                ));
            }
            return target_scope
                .exported_symbols
                .get(resolved_member)
                .cloned()
                .ok_or_else(|| format!("Unknown type: {}", name));
        }
        if let Some(curr) = curr_mod
            && let Some(scope) = self.module_scopes.get(curr)
            && let Some(mangled) = scope.visible_symbols.get(name)
        {
            self.mark_import_symbol_used(curr, name);
            return Ok(mangled.clone());
        }
        Ok(name.to_string())
    }

    pub fn resolve_type(&mut self, ast_ty: &pace_ast::Type) -> Result<Ty, String> {
        match ast_ty {
            pace_ast::Type::Named(id) => {
                if let Some(param_ty) = self.alias_type_params.get(id.name.as_str()).cloned() {
                    return Ok(param_ty);
                }
                match id.name.as_str() {
                    "Int" | "int" => {
                        self.hover_info.insert(id.span, "int".to_string());
                        Ok(Ty::Int)
                    }
                    "Float" | "float" => {
                        self.hover_info.insert(id.span, "float".to_string());
                        Ok(Ty::Float)
                    }
                    "String" | "string" => {
                        self.hover_info.insert(id.span, "string".to_string());
                        Ok(Ty::String)
                    }
                    "StringBuilder" => {
                        self.hover_info.insert(id.span, "StringBuilder".to_string());
                        Ok(Ty::StringBuilder)
                    }
                    "Bytes" => {
                        self.hover_info.insert(id.span, "Bytes".to_string());
                        Ok(Ty::Bytes)
                    }
                    "CStr" => {
                        self.hover_info.insert(id.span, "CStr".to_string());
                        Ok(Ty::CStr)
                    }
                    "uint8" | "u8" => {
                        self.hover_info.insert(id.span, "uint8".to_string());
                        Ok(Ty::UInt8)
                    }
                    "i8" | "int8" | "c_char" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::Int8)
                    }
                    "i16" | "int16" | "c_short" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::Int16)
                    }
                    "i32" | "int32" | "c_int" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::Int32)
                    }
                    "i64" | "int64" | "c_ssize" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::Int64)
                    }
                    "u16" | "uint16" | "c_ushort" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::UInt16)
                    }
                    "u32" | "uint32" | "c_uint" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::UInt32)
                    }
                    "u64" | "uint64" | "c_size" => {
                        self.hover_info.insert(id.span, id.name.to_string());
                        Ok(Ty::UInt64)
                    }
                    "f32" | "float32" => {
                        self.hover_info.insert(id.span, "f32".to_string());
                        Ok(Ty::Float32)
                    }
                    "f64" | "float64" => {
                        self.hover_info.insert(id.span, "float".to_string());
                        Ok(Ty::Float)
                    }
                    "Ptr" => {
                        self.hover_info.insert(id.span, "Ptr<void>".to_string());
                        Ok(Ty::Ptr(Box::new(Ty::Void)))
                    }
                    "Any" => {
                        self.hover_info.insert(id.span, "Any".to_string());
                        Ok(Ty::Any)
                    }
                    "Bool" | "bool" => {
                        self.hover_info.insert(id.span, "bool".to_string());
                        Ok(Ty::Bool)
                    }
                    "Unit" | "Void" | "void" => {
                        self.hover_info.insert(id.span, "Unit".to_string());
                        Ok(Ty::Void)
                    }
                    "Never" => {
                        self.hover_info.insert(id.span, "Never".to_string());
                        Ok(Ty::Never)
                    }
                    other => {
                        let mangled_name = self.resolve_named_mangled(other)?;

                        if let Some(&(hir_id, kind)) = self.named_types.get(&mangled_name) {
                            if let Some(&def_span) = self.global_spans.get(&mangled_name) {
                                self.definition_info.insert(id.span, def_span);
                            }
                            let kind_kw = match kind {
                                0 => "struct",
                                1 => "class",
                                3 => "actor",
                                _ => "enum",
                            };
                            self.hover_info
                                .insert(id.span, format!("{} {}", kind_kw, other));
                            if kind == 1 {
                                return Ok(Ty::Class(hir_id));
                            } else if kind == 0 {
                                return Ok(Ty::Struct(hir_id));
                            } else if kind == 3 {
                                return Ok(Ty::Actor(hir_id));
                            } else {
                                return Ok(Ty::Enum(hir_id));
                            }
                        }
                        if let Some((generic_params, target_ty, def_mod)) =
                            self.type_aliases.get(&mangled_name).cloned()
                        {
                            if let Some(&def_span) = self.global_spans.get(&mangled_name) {
                                self.definition_info.insert(id.span, def_span);
                            }
                            let expanded = self.expand_type_alias(
                                other,
                                &mangled_name,
                                generic_params.as_deref(),
                                &target_ty,
                                &def_mod,
                                &[],
                            )?;
                            self.hover_info.insert(
                                id.span,
                                format!("type {} = {}", other, self.display_ty(&expanded)),
                            );
                            return Ok(expanded);
                        }
                        // Check if it's a generic template being used without arguments
                        if self.generic_templates.contains_key(&mangled_name) {
                            return Err(format!("Type {} requires generic arguments", other));
                        }
                        Err(format!("Unknown type: {}", other))
                    }
                }
            }
            pace_ast::Type::Generic(base, args, _) => {
                if let pace_ast::Type::Named(id) = &**base {
                    if id.name.as_str() == "Future" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        return Ok(Ty::Future(Box::new(inner)));
                    }
                    if id.name.as_str() == "Weak" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        if !Self::is_strong_rc_ty(&inner) {
                            return Err(format!(
                                "Weak<T> requires a reference-counted type, found '{}'",
                                self.display_ty(&inner)
                            ));
                        }
                        return Ok(Ty::Weak(Box::new(inner)));
                    }
                    if id.name.as_str() == "Option" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        return Ok(Ty::Optional(Box::new(inner)));
                    }
                    if id.name.as_str() == "Result" && args.len() == 2 {
                        let ok = self.resolve_type(&args[0])?;
                        let err = self.resolve_type(&args[1])?;
                        return Ok(Ty::Result(Box::new(ok), Box::new(err)));
                    }
                    if id.name.as_str() == "List" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        return Ok(Ty::List(Box::new(inner)));
                    }
                    if id.name.as_str() == "Map" && args.len() == 2 {
                        let k = self.resolve_type(&args[0])?;
                        let v = self.resolve_type(&args[1])?;
                        self.validate_hashable_collection_key(&k, "Map")?;
                        return Ok(Ty::Map(Box::new(k), Box::new(v)));
                    }
                    if id.name.as_str() == "Set" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        self.validate_hashable_collection_key(&inner, "Set")?;
                        return Ok(Ty::Set(Box::new(inner)));
                    }
                    if id.name.as_str() == "Ptr" && args.len() == 1 {
                        let inner = self.resolve_type(&args[0])?;
                        return Ok(Ty::Ptr(Box::new(inner)));
                    }
                    let mangled_name = self.resolve_named_mangled(id.name.as_str())?;
                    if let Some(&def_span) = self.global_spans.get(&mangled_name) {
                        self.definition_info.insert(id.span, def_span);
                    }
                    if let Some((generic_params, target_ty, def_mod)) =
                        self.type_aliases.get(&mangled_name).cloned()
                    {
                        let expanded = self.expand_type_alias(
                            id.name.as_str(),
                            &mangled_name,
                            generic_params.as_deref(),
                            &target_ty,
                            &def_mod,
                            args,
                        )?;
                        self.hover_info.insert(
                            id.span,
                            format!("type {} = {}", id.name, self.display_ty(&expanded)),
                        );
                        return Ok(expanded);
                    }
                    let gname = if self.generic_templates.contains_key(&mangled_name) {
                        mangled_name
                    } else {
                        id.name.to_string()
                    };
                    let inst = self.instantiate_generic(&gname, args)?;
                    self.hover_info.insert(id.span, self.display_ty(&inst));
                    Ok(inst)
                } else {
                    Err("Complex generic base types not supported".to_string())
                }
            }
            pace_ast::Type::Optional(inner_ty, _) => {
                let inner = self.resolve_type(inner_ty)?;
                Ok(Ty::Optional(Box::new(inner)))
            }
            pace_ast::Type::Closure(params, ret, _) => {
                let mut param_tys = Vec::new();
                for p in params {
                    param_tys.push(self.resolve_type(p)?);
                }
                let ret_ty = self.resolve_type(ret)?;
                Ok(Ty::Closure(param_tys, Box::new(ret_ty)))
            }
            pace_ast::Type::Tuple(elems, _) => {
                let mut elem_tys = Vec::with_capacity(elems.len());
                for e in elems {
                    elem_tys.push(self.resolve_type(e)?);
                }
                let id = self.ensure_tuple_struct(&elem_tys);
                Ok(Ty::Struct(id))
            }
            pace_ast::Type::Array(elem, len, _) => {
                let elem_ty = self.resolve_type(elem)?;
                Ok(Ty::Array(Box::new(elem_ty), *len))
            }
            pace_ast::Type::DynTrait(inner, _) => {
                let trait_id = self.resolve_trait_hir_id(inner, self.current_module.as_deref())?;
                Ok(Ty::DynTrait(trait_id))
            }
        }
    }

    fn expand_type_alias(
        &mut self,
        display_name: &str,
        mangled_name: &str,
        generic_params: Option<&[GenericParamSpec]>,
        target_ty: &pace_ast::Type,
        def_mod: &str,
        args: &[pace_ast::Type],
    ) -> Result<Ty, String> {
        if self.expanding_aliases.iter().any(|a| a == mangled_name) {
            return Err(format!("Cyclic type alias '{}'", display_name));
        }

        let resolved_args: Vec<Ty> = args
            .iter()
            .map(|arg| self.resolve_type(arg))
            .collect::<Result<_, _>>()?;

        let params = generic_params.unwrap_or(&[]);
        if params.is_empty() && !resolved_args.is_empty() {
            return Err(format!(
                "Type alias '{}' does not take generic arguments",
                display_name
            ));
        }
        if resolved_args.len() > params.len() {
            return Err(format!(
                "Type alias '{}' expects at most {} generic argument(s), got {}",
                display_name,
                params.len(),
                resolved_args.len()
            ));
        }

        let prev_module = self.current_module.clone();
        let prev_subst = std::mem::take(&mut self.alias_type_params);
        self.current_module = Some(def_mod.to_string());
        self.expanding_aliases.push(mangled_name.to_string());

        let result = (|| {
            for (i, (param_sym, _, default_ty)) in params.iter().enumerate() {
                let arg_ty = if i < resolved_args.len() {
                    resolved_args[i].clone()
                } else if let Some(def) = default_ty {
                    self.resolve_type(def)?
                } else {
                    return Err(format!(
                        "Type alias '{}' requires generic argument for '{}'",
                        display_name, param_sym
                    ));
                };
                self.alias_type_params.insert(param_sym.to_string(), arg_ty);
            }
            self.resolve_type(target_ty)
        })();

        self.expanding_aliases.pop();
        self.alias_type_params = prev_subst;
        self.current_module = prev_module;
        result
    }

    pub(super) fn is_sendable(&mut self, ty: &Ty) -> bool {
        fn check(
            tc: &mut TypeChecker,
            ty: &Ty,
            visited: &mut std::collections::HashSet<pace_hir::HirId>,
        ) -> bool {
            match ty {
                Ty::Int
                | Ty::Float
                | Ty::String
                | Ty::Bool
                | Ty::CStr
                | Ty::Int8
                | Ty::Int16
                | Ty::Int32
                | Ty::Int64
                | Ty::UInt8
                | Ty::UInt16
                | Ty::UInt32
                | Ty::UInt64
                | Ty::Float32
                | Ty::Void
                | Ty::Never
                | Ty::Actor(_)
                | Ty::Function(_, _) => true,
                Ty::Optional(inner) | Ty::Future(inner) | Ty::Array(inner, _) => {
                    check(tc, inner, visited)
                }
                Ty::Weak(inner) => matches!(inner.as_ref(), Ty::Actor(_)),
                Ty::Result(ok, err) => check(tc, ok, visited) && check(tc, err, visited),
                Ty::Struct(id) => {
                    if !visited.insert(*id) {
                        return true;
                    }
                    let fields = tc.struct_defs.get(id).cloned();
                    let ok = fields
                        .is_some_and(|fields| fields.iter().all(|f| check(tc, &f.ty, visited)));
                    visited.remove(id);
                    ok
                }
                Ty::Enum(id) => {
                    if !visited.insert(*id) {
                        return true;
                    }
                    let variants = tc.enum_defs.get(id).cloned();
                    let ok = variants.is_some_and(|variants| {
                        variants.iter().all(|v| match &v.fields {
                            None => true,
                            Some(fields) => fields.iter().all(|(_, fty)| {
                                tc.resolve_type(fty)
                                    .is_ok_and(|resolved| check(tc, &resolved, visited))
                            }),
                        })
                    });
                    visited.remove(id);
                    ok
                }
                Ty::Class(_)
                | Ty::DynTrait(_)
                | Ty::Closure(_, _)
                | Ty::List(_)
                | Ty::Map(_, _)
                | Ty::Set(_)
                | Ty::StringBuilder
                | Ty::Bytes
                | Ty::Ptr(_)
                | Ty::Any => false,
            }
        }
        check(self, ty, &mut std::collections::HashSet::new())
    }

    pub(super) fn is_strong_rc_ty(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::Class(_)
                | Ty::Actor(_)
                | Ty::DynTrait(_)
                | Ty::String
                | Ty::List(_)
                | Ty::Map(_, _)
                | Ty::Set(_)
                | Ty::StringBuilder
                | Ty::Bytes
                | Ty::Any
                | Ty::Closure(_, _)
                | Ty::Future(_)
        )
    }

    pub fn display_ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Int => "int".to_string(),
            Ty::Float => "float".to_string(),
            Ty::String => "string".to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Void => "Unit".to_string(),
            Ty::Never => "Never".to_string(),
            Ty::Optional(inner) => format!("{}?", self.display_ty(inner)),
            Ty::Weak(inner) => format!("Weak<{}>", self.display_ty(inner)),
            Ty::Future(inner) => format!("Future<{}>", self.display_ty(inner)),
            Ty::Result(ok, err) => {
                format!("Result<{}, {}>", self.display_ty(ok), self.display_ty(err))
            }
            Ty::List(inner) => format!("List<{}>", self.display_ty(inner)),
            Ty::Array(inner, len) => format!("[{}; {}]", self.display_ty(inner), len),
            Ty::Map(k, v) => format!("Map<{}, {}>", self.display_ty(k), self.display_ty(v)),
            Ty::Set(inner) => format!("Set<{}>", self.display_ty(inner)),
            Ty::StringBuilder => "StringBuilder".to_string(),
            Ty::Bytes => "Bytes".to_string(),
            Ty::CStr => "CStr".to_string(),
            Ty::Int8 => "i8".to_string(),
            Ty::Int16 => "i16".to_string(),
            Ty::Int32 => "i32".to_string(),
            Ty::Int64 => "i64".to_string(),
            Ty::UInt8 => "uint8".to_string(),
            Ty::UInt16 => "u16".to_string(),
            Ty::UInt32 => "u32".to_string(),
            Ty::UInt64 => "u64".to_string(),
            Ty::Float32 => "f32".to_string(),
            Ty::Ptr(inner) => {
                if **inner == Ty::Void {
                    "Ptr".to_string()
                } else {
                    format!("Ptr<{}>", self.display_ty(inner))
                }
            }
            Ty::Any => "Any".to_string(),
            Ty::Function(args, ret) => {
                let args_str = args
                    .iter()
                    .map(|a| self.display_ty(a))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("fn({}) -> {}", args_str, self.display_ty(ret))
            }
            Ty::Closure(args, ret) => {
                let args_str = args
                    .iter()
                    .map(|a| self.display_ty(a))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("({}) => {}", args_str, self.display_ty(ret))
            }
            Ty::DynTrait(id) => {
                if let Some(name) = self.trait_id_to_name.get(id) {
                    if let Some((_, base)) = name.split_once('_') {
                        return format!("dyn {}", base);
                    }
                    return format!("dyn {}", name);
                }
                format!("dyn Trait({})", id.0)
            }
            Ty::Struct(id) | Ty::Class(id) | Ty::Enum(id) | Ty::Actor(id) => {
                // Try to find the name in named_types (reverse lookup)
                for (name, (nid, _)) in &self.named_types {
                    if nid == id {
                        if let Some(clean) = self.display_names.get(name) {
                            return clean.clone();
                        }
                        if let Some((_, base)) = name.split_once('_') {
                            return base.to_string();
                        }
                        return name.to_string();
                    }
                }
                format!("{:?}", ty)
            }
        }
    }
}
