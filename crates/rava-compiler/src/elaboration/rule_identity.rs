//! Stable rule fingerprints over significant source and reachable declarations.
use super::*;
use sha2::{Digest, Sha256};
mod closure;

fn type_names(ty: &Ty, names: &mut BTreeSet<String>) {
    match ty {
        Ty::Named(name, args) => {
            names.insert(name.clone());
            for ty in args {
                type_names(ty, names);
            }
        }
        Ty::Function(args, result, _) => {
            for (_, ty) in args {
                type_names(ty, names);
            }
            type_names(result, names);
        }
        _ => {}
    }
}
// These AST types have passed the checker's type depth/node admission.
fn source_type_names(ty: &ast::Type, names: &mut BTreeSet<String>) {
    match ty {
        ast::Type::Named(ty) => {
            names.insert(ty.name.clone());
        }
        ast::Type::Applied(ty) => {
            names.insert(ty.name.clone());
            for argument in &ty.arguments {
                source_type_names(argument, names);
            }
        }
        ast::Type::Function(ty) => {
            for (_, parameter) in &ty.parameters {
                source_type_names(parameter, names);
            }
            source_type_names(&ty.result, names);
        }
        _ => {}
    }
}
fn target(value: &Target, functions: &mut BTreeSet<usize>, types: &mut BTreeSet<String>) {
    match value {
        Target::Named(index, args) => {
            functions.insert(*index);
            for ty in args {
                type_names(ty, types);
            }
        }
        Target::Local(e) => expression(e, functions, types),
        Target::Primitive(_, signature)
        | Target::Standard(_, signature)
        | Target::Adapter(_, signature) => {
            type_names(&signature.result, types);
            for (_, ty) in &signature.parameters {
                type_names(ty, types);
            }
        }
    }
}
fn expression(e: &Expr, functions: &mut BTreeSet<usize>, types: &mut BTreeSet<String>) {
    type_names(&e.ty, types);
    match &e.kind {
        Kind::Missing(_) => {}
        Kind::Binding(binding) => type_names(&binding.ty, types),
        Kind::Literal(_) => {}
        Kind::Construct { payload, .. } => {
            if let Some(e) = payload {
                expression(e, functions, types);
            }
        }
        Kind::Record(fields) => {
            for (_, e) in fields {
                expression(e, functions, types);
            }
        }
        Kind::List(values) => {
            for e in values {
                expression(e, functions, types);
            }
        }
        Kind::Pair(a, b) | Kind::Binary(_, a, b) => {
            expression(a, functions, types);
            expression(b, functions, types);
        }
        Kind::Unary(_, e) | Kind::Project(e, ..) | Kind::Coerce(e) | Kind::Propagate(e, _) => {
            expression(e, functions, types)
        }
        Kind::Call {
            target: t,
            arguments,
        } => {
            target(t, functions, types);
            for (_, e) in arguments {
                expression(e, functions, types);
            }
        }
        Kind::Function {
            target: t,
            captures,
        } => {
            target(t, functions, types);
            for b in captures {
                type_names(&b.ty, types);
            }
        }
        Kind::Conditional(a, b, c) => {
            expression(a, functions, types);
            expression(b, functions, types);
            expression(c, functions, types);
        }
        Kind::Match { subject, arms, .. } => {
            expression(subject, functions, types);
            for arm in arms {
                if let Some(e) = &arm.guard {
                    expression(e, functions, types);
                }
                statements(&arm.body, functions, types);
            }
        }
        Kind::Pipeline {
            initial,
            stages,
            result,
            ..
        } => {
            expression(initial, functions, types);
            for (_, e) in stages {
                expression(e, functions, types);
            }
            expression(result, functions, types);
        }
        Kind::Repeat { initial, body, .. } => {
            expression(initial, functions, types);
            statements(body, functions, types);
        }
        Kind::Extract(e, index) => {
            expression(e, functions, types);
            if let Some(e) = index {
                expression(e, functions, types);
            }
        }
    }
}
fn statements(body: &[Statement], functions: &mut BTreeSet<usize>, types: &mut BTreeSet<String>) {
    for statement in body {
        match statement {
            Statement::Let(binding, e) => {
                type_names(&binding.ty, types);
                expression(e, functions, types);
            }
            Statement::Return(e) | Statement::Yield(e, _) | Statement::Perform(e) => {
                expression(e, functions, types)
            }
            Statement::Exit { value, .. } => {
                if let Some(e) = value {
                    expression(e, functions, types);
                }
            }
            Statement::ForEach { input, body, .. } => {
                expression(input, functions, types);
                statements(body, functions, types);
            }
        }
    }
}
impl Checker<'_> {
    fn fingerprint_identity<'a>(&'a self, name: &'a str) -> &'a str {
        self.standard_intrinsics
            .linked_symbols
            .as_ref()
            .and_then(|symbols| symbols.canonical(name))
            .map(|bytes| std::str::from_utf8(bytes).expect("canonical key JSON is UTF-8"))
            .unwrap_or(name)
    }
    fn dependency_display<'a>(&'a self, name: &'a str) -> &'a str {
        self.standard_intrinsics
            .linked_symbols
            .as_ref()
            .and_then(|symbols| symbols.key(name).and_then(|key| symbols.display(key)))
            .unwrap_or(name)
    }
    fn function_identity<'a>(&'a self, function: &'a Function) -> &'a str {
        self.standard_intrinsics
            .linked_symbols
            .as_ref()
            .and_then(|symbols| {
                function
                    .source_origin
                    .as_ref()
                    .and_then(|origin| symbols.spelling(&origin.declaration))
            })
            .unwrap_or(&function.name)
    }
    fn significant(&self, span: Span) -> String {
        self.significant_range(span, span.range())
    }
    fn significant_range(&self, origin: Span, range: std::ops::Range<usize>) -> String {
        let mut text = String::new();
        let mut newline = false;
        for token in &self.module.tokens {
            if token.span.file() != origin.file()
                || token.span.revision() != origin.revision()
                || token.span.range().start < range.start
                || token.span.range().end > range.end
            {
                continue;
            }
            match token.kind {
                ast::Kind::Space | ast::Kind::Comment | ast::Kind::Eof => continue,
                ast::Kind::Indent | ast::Kind::Dedent | ast::Kind::Newline if text.is_empty() => {
                    continue;
                }
                ast::Kind::Newline if newline => continue,
                _ => {}
            }
            newline = matches!(token.kind, ast::Kind::Newline);
            text.push_str(&format!("{:?};", token.kind));
        }
        text
    }
    fn referenced_types(
        &self,
        origin: Span,
        range: std::ops::Range<usize>,
        names: &mut BTreeSet<String>,
    ) {
        if self.standard_intrinsics.linked_symbols.is_some() {
            use rava_core::SemanticFactDetails;
            let origins = self.semantic_origins.borrow();
            let start = (
                origin.file(),
                origin.revision(),
                range.start,
                0,
                String::new(),
            );
            let end = (
                origin.file(),
                origin.revision(),
                range.end,
                usize::MAX,
                String::new(),
            );
            for (_, reference) in origins.range(start..=end) {
                if reference.span.range().end <= range.end
                    && matches!(&reference.details, SemanticFactDetails::Reference { role } if role == "type")
                    && (self.aliases.contains_key(&reference.identity)
                        || self.declarations.contains_key(&reference.identity))
                {
                    names.insert(reference.identity.clone());
                }
            }
            return;
        }
        for token in &self.module.tokens {
            if token.span.file() != origin.file()
                || token.span.revision() != origin.revision()
                || token.span.range().start < range.start
                || token.span.range().end > range.end
            {
                continue;
            }
            if let ast::Kind::Word(name) = &token.kind
                && (self.aliases.contains_key(name) || self.declarations.contains_key(name))
            {
                names.insert(name.clone());
            }
        }
    }
    fn alias_range(&self, alias: &ast::AliasDeclaration) -> std::ops::Range<usize> {
        let start = alias.name_span.range().start;
        let end = self
            .module
            .tokens
            .iter()
            .find(|t| {
                t.span.file() == alias.name_span.file()
                    && t.span.revision() == alias.name_span.revision()
                    && t.span.range().start >= start
                    && matches!(t.kind, ast::Kind::Newline)
            })
            .map_or(alias.name_span.range().end, |t| t.span.range().end);
        start..end
    }
    fn rule_vocabulary(&self, rule: &narrative::RuleInfo, pieces: &mut BTreeSet<String>) {
        if let ast::RuleBody::Sentence { members, .. } = &rule.declaration.body {
            let noun = self
                .authored_rule_name(&rule.declaration.name)
                .split_whitespace()
                .last()
                .expect("checked sentence");
            if let Some(declaration) = self
                .module
                .nouns
                .iter()
                .find(|n| n.span.file() == rule.declaration.span.file() && n.name == noun)
            {
                pieces.insert(format!("noun:{}", self.significant(declaration.span)));
            }
            if let Some(declaration) = self
                .module
                .members
                .iter()
                .find(|m| m.span.file() == rule.declaration.span.file() && &m.name == members)
            {
                pieces.insert(format!("members:{}", self.significant(declaration.span)));
            }
        }
    }
    pub(super) fn fingerprint_rules_imported(
        &mut self,
        store: &checked_rows::store::CheckedRowStore<'_>,
        retained: usize,
    ) -> Result<usize, Diagnostic> {
        closure::check_rules(self, store, retained)
    }
    pub(super) fn fingerprint_rules(&mut self) -> Result<(), Diagnostic> {
        for (name, rule) in self.rules.clone() {
            let mut functions = BTreeSet::from([rule.function]);
            let mut types = BTreeSet::new();
            let mut seen = BTreeSet::new();
            let mut declarations = BTreeSet::new();
            let mut pieces = BTreeSet::new();
            let mut names = BTreeSet::new();
            while !functions.is_empty() || !types.is_empty() {
                while let Some(index) = functions.pop_first() {
                    if !seen.insert(index) {
                        continue;
                    }
                    let function = self.functions[index].as_ref().ok_or_else(|| {
                        crate::failures::internal(
                            crate::failures::Check::RuleDependencyIsMissingACheckedBody,
                            "R031",
                            rule.declaration.span,
                        )
                    })?;
                    for dependency in self.rules.values().filter(|rule| rule.function == index) {
                        self.rule_vocabulary(dependency, &mut pieces);
                    }
                    let identity = if function.lambda {
                        "expression"
                    } else {
                        let name = self.function_identity(function);
                        names.insert(name.to_owned());
                        self.fingerprint_identity(name)
                    };
                    pieces.insert(format!("{identity}:{}", self.significant(function.span)));
                    self.referenced_types(function.span, function.span.range(), &mut types);
                    type_names(&function.signature.result, &mut types);
                    for (_, ty) in &function.signature.parameters {
                        type_names(ty, &mut types);
                    }
                    statements(&function.body, &mut functions, &mut types);
                    for capture in &function.captures {
                        if self.globals.contains_key(&capture.name) {
                            functions.insert(self.names[&format!("$init:{}", capture.name)]);
                        }
                    }
                }
                while let Some(name) = types.pop_first() {
                    if !declarations.insert(name.clone()) {
                        continue;
                    }
                    if let Some(rule_name) = name.strip_prefix("$Validated:") {
                        let dependency = self.rules.get(rule_name).ok_or_else(|| {
                            interface_concepts::reference_failure(
                                "rule dependency",
                                "A validation type keeps its original checked rule.",
                                rule.declaration.span,
                            )
                        })?;
                        functions.insert(dependency.function);
                        continue;
                    }
                    if let Some(decl) = self.declarations.get(&name) {
                        names.insert(name.clone());
                        pieces.insert(format!(
                            "type {}:{}",
                            self.fingerprint_identity(&name),
                            self.significant(decl.span())
                        ));
                        if self.standard_intrinsics.linked_symbols.is_some() {
                            match decl {
                                Declaration::Record(record) => {
                                    for field in &record.fields {
                                        source_type_names(&field.ty, &mut types);
                                    }
                                }
                                Declaration::Variant(variant) => {
                                    for case in &variant.cases {
                                        if let Some(payload) = &case.payload {
                                            source_type_names(payload, &mut types);
                                        }
                                    }
                                }
                            }
                        } else {
                            // Legacy fingerprints retain their original token closure.
                            for token in &self.module.tokens {
                                if token.span.file() != decl.span().file()
                                    || token.span.revision() != decl.span().revision()
                                    || token.span.range().start < decl.span().range().start
                                    || token.span.range().end > decl.span().range().end
                                {
                                    continue;
                                }
                                if let ast::Kind::Word(value) = &token.kind
                                    && (self.declarations.contains_key(value)
                                        || self.aliases.contains_key(value))
                                {
                                    types.insert(value.clone());
                                }
                            }
                        }
                    }
                    if let Some(alias) = self.aliases.get(&name) {
                        pieces.insert(format!(
                            "alias {}:{}",
                            self.fingerprint_identity(&name),
                            self.significant_range(alias.name_span, self.alias_range(alias))
                        ));
                        if self.standard_intrinsics.linked_symbols.is_some() {
                            source_type_names(&alias.target, &mut types);
                        } else {
                            self.referenced_types(
                                alias.name_span,
                                self.alias_range(alias),
                                &mut types,
                            );
                        }
                    }
                }
            }
            pieces.insert(format!("rule:{}", self.significant(rule.declaration.span)));
            self.rule_vocabulary(&rule, &mut pieces);
            let qualified = if self.standard_intrinsics.linked_symbols.is_some() {
                self.fingerprint_identity(&name).to_owned()
            } else {
                self.module
                    .domain
                    .as_ref()
                    .map_or_else(|| name.clone(), |d| format!("{d}.{name}"))
            };
            let mut hash = Sha256::new();
            hash.update(b"Rava rule v0.1\0");
            hash.update(qualified.as_bytes());
            for piece in pieces {
                hash.update((piece.len() as u64).to_be_bytes());
                hash.update(piece.as_bytes());
            }
            let dependencies = names
                .iter()
                .map(|name| self.dependency_display(name).to_owned())
                .collect();
            let info = self.rules.get_mut(&name).expect("registered rule");
            info.fingerprint = format!("{:x}", hash.finalize());
            info.dependencies = dependencies;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "rule_identity_tests.rs"]
mod tests;
