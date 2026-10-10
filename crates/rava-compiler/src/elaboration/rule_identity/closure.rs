//! Original rule dependencies retain each checked row's own ordinals and names.
use super::*;
use crate::{
    elaboration::checked_rows::{CheckedRowView, store::CheckedRowStore},
    package::interface::admission::{Budget, MAXIMUM, btree_comparisons},
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::{ModuleIdentity, SymbolKey};
use std::{
    fmt::{self, Write},
    mem::{align_of, size_of},
};

enum Job<'a, 'm> {
    Function(CheckedRowView<'a, 'm>, usize),
    Type(CheckedRowView<'a, 'm>, String),
}
enum Node<'a> {
    Type(&'a Ty),
    Expression(&'a Expr),
    Statements(&'a [Statement]),
    Target(&'a Target),
}
struct Walk<'a, 'm> {
    budget: Budget,
    work: usize,
    functions: BTreeSet<(usize, usize)>,
    types: BTreeSet<(usize, String)>,
    pending: Vec<Job<'a, 'm>>,
    pieces: BTreeSet<String>,
    names: BTreeSet<String>,
    originals: BTreeMap<(&'a SymbolKey, SourceDerivation), (String, Span)>,
}
fn symbol_cost(key: &SymbolKey) -> usize {
    let owner = match &key.module {
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.len() + domain.len(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.len() + domain.len(),
    };
    key.name
        .iter()
        .fold(owner + 2, |cost, name| cost.saturating_add(name.len() + 1))
}
fn tree<K, V>(count: usize) -> usize {
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    (1 + count.saturating_sub(1) / 5).saturating_mul(
        13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment,
    )
}
impl<'a, 'm> Walk<'a, 'm> {
    fn step(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.work = self.work.saturating_add(count);
        if self.work > MAX_INFERENCE_WORK {
            return Err(type_diagnostics::limit(
                "rule dependency steps",
                MAX_INFERENCE_WORK,
                self.work,
                "R031",
                self.budget.span(),
            ));
        }
        Ok(())
    }
    fn lookup(&mut self, count: usize, length: usize) -> Result<(), Diagnostic> {
        self.step(
            btree_comparisons(count).saturating_mul(length.saturating_mul(2).saturating_add(2)),
        )
    }
    fn entry<K, V>(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.budget
            .reserve(tree::<K, V>(count + 1) - tree::<K, V>(count))
    }
    fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        self.step(value.len() + 1)?;
        self.join(&[value])
    }
    fn join(&mut self, values: &[&str]) -> Result<String, Diagnostic> {
        let length = values
            .iter()
            .fold(0usize, |n, value| n.saturating_add(value.len()));
        self.step(length + values.len())?;
        self.budget.reserve(length)?;
        let mut text = String::new();
        text.try_reserve_exact(length)
            .map_err(|_| self.budget.failure(MAXIMUM + 1))?;
        self.budget.reserve(text.capacity() - length)?;
        for value in values {
            text.push_str(value);
        }
        Ok(text)
    }
    fn push<T>(&mut self, values: &mut Vec<T>, value: T) -> Result<(), Diagnostic> {
        self.step(1)?;
        if values.len() == values.capacity() {
            let count = values.capacity().saturating_mul(2).max(8);
            let mut replacement = self.budget.vector(count)?;
            self.step(
                values
                    .len()
                    .saturating_mul(size_of::<T>().div_ceil(size_of::<usize>()) + 1),
            )?;
            replacement.append(values);
            let old = std::mem::replace(values, replacement);
            let bytes = old.capacity() * size_of::<T>();
            drop(old);
            self.budget.release(bytes);
        }
        values.push(value);
        Ok(())
    }
    fn job(&mut self, value: Job<'a, 'm>) -> Result<(), Diagnostic> {
        let mut pending = std::mem::take(&mut self.pending);
        let result = self.push(&mut pending, value);
        self.pending = pending;
        result
    }
    fn function(&mut self, view: CheckedRowView<'a, 'm>, ordinal: usize) -> Result<(), Diagnostic> {
        let key = (std::ptr::from_ref(view.checker()) as usize, ordinal);
        self.lookup(self.functions.len(), 2)?;
        if self.functions.contains(&key) {
            return Ok(());
        }
        self.lookup(self.functions.len(), 2)?;
        self.entry::<(usize, usize), ()>(self.functions.len())?;
        self.functions.insert(key);
        self.job(Job::Function(view, ordinal))
    }
    fn ty(&mut self, view: CheckedRowView<'a, 'm>, name: &str) -> Result<(), Diagnostic> {
        let owner = std::ptr::from_ref(view.checker()) as usize;
        let key = (owner, self.text(name)?);
        self.lookup(self.types.len(), name.len())?;
        if self.types.contains(&key) {
            self.budget.release(key.1.capacity());
            return Ok(());
        }
        self.lookup(self.types.len(), name.len())?;
        self.entry::<(usize, String), ()>(self.types.len())?;
        self.types.insert(key);
        let name = self.text(name)?;
        self.job(Job::Type(view, name))
    }
    fn name(&mut self, value: &str) -> Result<(), Diagnostic> {
        self.lookup(self.names.len(), value.len())?;
        if !self.names.contains(value) {
            self.entry::<String, ()>(self.names.len())?;
            let owned = self.text(value)?;
            self.lookup(self.names.len(), owned.len())?;
            self.names.insert(owned);
        }
        Ok(())
    }
    fn piece(&mut self, value: String) -> Result<(), Diagnostic> {
        self.lookup(self.pieces.len(), value.len())?;
        if self.pieces.contains(&value) {
            self.budget.release(value.capacity());
        } else {
            self.entry::<String, ()>(self.pieces.len())?;
            self.lookup(self.pieces.len(), value.len())?;
            self.pieces.insert(value);
        }
        Ok(())
    }
    fn source(
        &mut self,
        checker: &Checker<'_>,
        origin: Span,
        range: std::ops::Range<usize>,
    ) -> Result<String, Diagnostic> {
        struct Count(usize);
        impl Write for Count {
            fn write_str(&mut self, text: &str) -> fmt::Result {
                self.0 = self.0.checked_add(text.len()).ok_or(fmt::Error)?;
                Ok(())
            }
        }
        fn emit(
            checker: &Checker<'_>,
            origin: Span,
            range: std::ops::Range<usize>,
            output: &mut impl Write,
        ) -> fmt::Result {
            let mut empty = true;
            let mut newline = false;
            for token in &checker.module.tokens {
                if token.span.file() != origin.file()
                    || token.span.revision() != origin.revision()
                    || token.span.range().start < range.start
                    || token.span.range().end > range.end
                {
                    continue;
                }
                match token.kind {
                    ast::Kind::Space | ast::Kind::Comment | ast::Kind::Eof => continue,
                    ast::Kind::Indent | ast::Kind::Dedent | ast::Kind::Newline if empty => continue,
                    ast::Kind::Newline if newline => continue,
                    _ => {}
                }
                newline = matches!(token.kind, ast::Kind::Newline);
                empty = false;
                write!(output, "{:?};", token.kind)?;
            }
            Ok(())
        }
        self.step(checker.module.tokens.len().saturating_mul(12))?;
        let mut count = Count(0);
        emit(checker, origin, range.clone(), &mut count)
            .map_err(|_| self.budget.failure(MAXIMUM + 1))?;
        self.step(count.0)?;
        self.budget.reserve(count.0)?;
        let mut text = String::new();
        text.try_reserve_exact(count.0)
            .map_err(|_| self.budget.failure(MAXIMUM + 1))?;
        self.budget.reserve(text.capacity() - count.0)?;
        self.step(
            checker
                .module
                .tokens
                .len()
                .saturating_mul(12)
                .saturating_add(count.0),
        )?;
        emit(checker, origin, range, &mut text).expect("String writing is infallible");
        Ok(text)
    }
    fn original(
        &mut self,
        identity: &'a SymbolKey,
        derivation: SourceDerivation,
        text: &str,
        at: Span,
    ) -> Result<(), Diagnostic> {
        let key = (identity, derivation);
        self.lookup(self.originals.len(), symbol_cost(identity))?;
        self.step(text.len().saturating_add(1))?;
        if let Some((previous, previous_at)) = self.originals.get(&key) {
            if previous != text {
                self.budget.reserve(32 * 1024)?;
                return Err(crate::package::diagnostics::interface_mismatch(
                    "rule dependency",
                    "first original",
                    "other original",
                    "significant source",
                    "the first checked dependency",
                    "a changed checked dependency",
                    *previous_at,
                    at,
                ));
            }
            return Ok(());
        }
        self.entry::<(&SymbolKey, SourceDerivation), (String, Span)>(self.originals.len())?;
        let text = self.text(text)?;
        self.lookup(self.originals.len(), symbol_cost(identity))?;
        self.originals.insert(key, (text, at));
        Ok(())
    }
    fn nodes(
        &mut self,
        view: CheckedRowView<'a, 'm>,
        initial: &[Node<'a>],
    ) -> Result<(), Diagnostic> {
        let mut pending = Vec::new();
        for node in initial {
            let node = match node {
                Node::Type(v) => Node::Type(v),
                Node::Expression(v) => Node::Expression(v),
                Node::Statements(v) => Node::Statements(v),
                Node::Target(v) => Node::Target(v),
            };
            self.push(&mut pending, node)?;
        }
        while let Some(node) = pending.pop() {
            self.step(1)?;
            match node {
                Node::Type(Ty::Named(name, args)) => {
                    self.ty(view, name)?;
                    for ty in args {
                        self.push(&mut pending, Node::Type(ty))?;
                    }
                }
                Node::Type(Ty::Function(args, result, _)) => {
                    for (_, ty) in args {
                        self.push(&mut pending, Node::Type(ty))?;
                    }
                    self.push(&mut pending, Node::Type(result))?;
                }
                Node::Type(_) => {}
                Node::Target(Target::Named(index, args)) => {
                    self.function(view, *index)?;
                    for ty in args {
                        self.push(&mut pending, Node::Type(ty))?;
                    }
                }
                Node::Target(Target::Local(e)) => self.push(&mut pending, Node::Expression(e))?,
                Node::Target(
                    Target::Primitive(_, sig) | Target::Standard(_, sig) | Target::Adapter(_, sig),
                ) => {
                    self.push(&mut pending, Node::Type(&sig.result))?;
                    for (_, ty) in &sig.parameters {
                        self.push(&mut pending, Node::Type(ty))?;
                    }
                }
                Node::Statements(body) => {
                    for statement in body {
                        match statement {
                            Statement::Let(binding, e) => {
                                self.push(&mut pending, Node::Type(&binding.ty))?;
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                            Statement::Return(e)
                            | Statement::Yield(e, _)
                            | Statement::Perform(e) => {
                                self.push(&mut pending, Node::Expression(e))?
                            }
                            Statement::Exit { value, .. } => {
                                if let Some(e) = value {
                                    self.push(&mut pending, Node::Expression(e))?;
                                }
                            }
                            Statement::ForEach { input, body, .. } => {
                                self.push(&mut pending, Node::Expression(input))?;
                                self.push(&mut pending, Node::Statements(body))?;
                            }
                        }
                    }
                }
                Node::Expression(e) => {
                    self.push(&mut pending, Node::Type(&e.ty))?;
                    match &e.kind {
                        Kind::Missing(_) | Kind::Literal(_) => {}
                        Kind::Binding(b) => self.push(&mut pending, Node::Type(&b.ty))?,
                        Kind::Construct { payload, .. } => {
                            if let Some(e) = payload {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                        Kind::Record(fields) => {
                            for (_, e) in fields {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                        Kind::List(values) => {
                            for e in values {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                        Kind::Pair(a, b) | Kind::Binary(_, a, b) => {
                            self.push(&mut pending, Node::Expression(a))?;
                            self.push(&mut pending, Node::Expression(b))?;
                        }
                        Kind::Unary(_, e)
                        | Kind::Project(e, ..)
                        | Kind::Coerce(e)
                        | Kind::Propagate(e, _) => self.push(&mut pending, Node::Expression(e))?,
                        Kind::Call { target, arguments } => {
                            self.push(&mut pending, Node::Target(target))?;
                            for (_, e) in arguments {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                        Kind::Function { target, captures } => {
                            self.push(&mut pending, Node::Target(target))?;
                            for b in captures {
                                self.push(&mut pending, Node::Type(&b.ty))?;
                            }
                        }
                        Kind::Conditional(a, b, c) => {
                            for e in [a, b, c] {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                        Kind::Match { subject, arms, .. } => {
                            self.push(&mut pending, Node::Expression(subject))?;
                            for arm in arms {
                                if let Some(e) = &arm.guard {
                                    self.push(&mut pending, Node::Expression(e))?;
                                }
                                self.push(&mut pending, Node::Statements(&arm.body))?;
                            }
                        }
                        Kind::Pipeline {
                            initial,
                            stages,
                            result,
                            ..
                        } => {
                            self.push(&mut pending, Node::Expression(initial))?;
                            for (_, e) in stages {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                            self.push(&mut pending, Node::Expression(result))?;
                        }
                        Kind::Repeat { initial, body, .. } => {
                            self.push(&mut pending, Node::Expression(initial))?;
                            self.push(&mut pending, Node::Statements(body))?;
                        }
                        Kind::Extract(e, index) => {
                            self.push(&mut pending, Node::Expression(e))?;
                            if let Some(e) = index {
                                self.push(&mut pending, Node::Expression(e))?;
                            }
                        }
                    }
                }
            }
        }
        let bytes = pending.capacity() * size_of::<Node<'_>>();
        drop(pending);
        self.budget.release(bytes);
        Ok(())
    }
    fn source_types(
        &mut self,
        view: CheckedRowView<'a, 'm>,
        ty: &'a ast::Type,
    ) -> Result<(), Diagnostic> {
        let mut pending = Vec::new();
        self.push(&mut pending, ty)?;
        while let Some(ty) = pending.pop() {
            self.step(1)?;
            match ty {
                ast::Type::Named(t) => self.ty(view, &t.name)?,
                ast::Type::Applied(t) => {
                    self.ty(view, &t.name)?;
                    for argument in &t.arguments {
                        self.push(&mut pending, argument)?;
                    }
                }
                ast::Type::Function(t) => {
                    for (_, p) in &t.parameters {
                        self.push(&mut pending, p)?;
                    }
                    self.push(&mut pending, &t.result)?;
                }
                _ => {}
            }
        }
        let bytes = pending.capacity() * size_of::<&ast::Type>();
        drop(pending);
        self.budget.release(bytes);
        Ok(())
    }
    fn vocabulary(
        &mut self,
        checker: &Checker<'_>,
        rule: &narrative::RuleInfo,
    ) -> Result<(), Diagnostic> {
        use crate::package::local::LinkedSymbols;
        if let ast::RuleBody::Sentence { members, .. } = &rule.declaration.body {
            let workspace = LinkedSymbols::query_work_metadata_bytes()
                + size_of::<std::str::SplitWhitespace<'_>>()
                + 10 * size_of::<usize>();
            self.budget.reserve(workspace)?;
            self.step(3)?;
            let key = checker
                .standard_intrinsics
                .linked_symbols
                .as_ref()
                .map(|symbols| symbols.key_with_work(&rule.declaration.name, &mut |n| self.step(n)))
                .transpose()?
                .flatten();
            let authored = key
                .filter(|key| key.kind == rava_source::identity::SymbolKind::Rule)
                .and_then(|key| key.name.first())
                .map_or(rule.declaration.name.as_str(), String::as_str);
            self.step(authored.len().saturating_add(1))?;
            let noun = authored
                .split_whitespace()
                .last()
                .expect("checked sentence");
            for declaration in &checker.module.nouns {
                self.step(2)?;
                if declaration.span.file() == rule.declaration.span.file()
                    && LinkedSymbols::compare_text_with_work(&declaration.name, noun, &mut |n| {
                        self.step(n)
                    })? == std::cmp::Ordering::Equal
                {
                    let text = self.source(checker, declaration.span, declaration.span.range())?;
                    let piece = self.join(&["noun:", &text])?;
                    self.budget.release(text.capacity());
                    drop(text);
                    self.piece(piece)?;
                    break;
                }
            }
            for declaration in &checker.module.members {
                self.step(2)?;
                if declaration.span.file() == rule.declaration.span.file()
                    && LinkedSymbols::compare_text_with_work(
                        &declaration.name,
                        members,
                        &mut |n| self.step(n),
                    )? == std::cmp::Ordering::Equal
                {
                    let text = self.source(checker, declaration.span, declaration.span.range())?;
                    let piece = self.join(&["members:", &text])?;
                    self.budget.release(text.capacity());
                    drop(text);
                    self.piece(piece)?;
                    break;
                }
            }
            self.budget.release(workspace);
        }
        Ok(())
    }
    fn referenced(
        &mut self,
        view: CheckedRowView<'a, 'm>,
        at: Span,
        range: std::ops::Range<usize>,
    ) -> Result<(), Diagnostic> {
        // Occurrences retain resolved alias identities after source type expansion.
        let checker = view.checker();
        let origins = checker.semantic_origins.borrow();
        for reference in origins.values() {
            self.step(8)?;
            if reference.span.file() == at.file()
                && reference.span.revision() == at.revision()
                && reference.span.range().start >= range.start
                && reference.span.range().end <= range.end
                && matches!(&reference.details, rava_core::SemanticFactDetails::Reference { role } if role == "type")
            {
                self.ty(view, &reference.identity)?;
            }
        }
        Ok(())
    }
}

fn collect<'a, 'm>(
    checker: &'a Checker<'m>,
    name: &str,
    rule: &'a narrative::RuleInfo,
    store: &'a CheckedRowStore<'_>,
    retained: usize,
) -> Result<Fingerprint, Diagnostic> {
    let at = rule.declaration.span;
    let mut budget = Budget::package(MAXIMUM, at, "rule dependency metadata bytes");
    budget.reserve(retained + size_of::<Walk<'_, '_>>() + 32 * 1024)?;
    budget.reserve(
        tree::<(usize, usize), ()>(0)
            + tree::<(usize, String), ()>(0)
            + 2 * tree::<String, ()>(0)
            + tree::<(&SymbolKey, SourceDerivation), (String, Span)>(0),
    )?;
    let mut walk = Walk {
        budget,
        work: 0,
        functions: BTreeSet::new(),
        types: BTreeSet::new(),
        pending: Vec::new(),
        pieces: BTreeSet::new(),
        names: BTreeSet::new(),
        originals: BTreeMap::new(),
    };
    walk.function(CheckedRowView::new(checker), rule.function)?;
    while let Some(job) = walk.pending.pop() {
        walk.step(1)?;
        match job {
            Job::Function(view, ordinal) => {
                let owner = view.checker();
                if let Some(slot) = view.imported_function(ordinal) {
                    for member in store.members(slot.family(), at)? {
                        let member = store.function_with_work(member, at, &mut |n| walk.step(n))?;
                        walk.function(member.view(), member.ordinal())?;
                    }
                    continue;
                }
                let function = owner
                    .functions
                    .get(ordinal)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| {
                        interface_concepts::reference_failure(
                            "rule dependency",
                            "A rule dependency needs its original checked body.",
                            at,
                        )
                    })?;
                walk.step(owner.rules.len().saturating_mul(2).saturating_add(1))?;
                for dependency in owner.rules.values().filter(|rule| rule.function == ordinal) {
                    walk.vocabulary(owner, dependency)?;
                }
                let name = owner.function_identity(function);
                let canonical = owner.fingerprint_identity(name);
                if !function.lambda {
                    walk.name(owner.dependency_display(name))?;
                }
                let source = walk.source(owner, function.span, function.span.range())?;
                let origin = function.source_origin.as_ref().ok_or_else(|| {
                    interface_concepts::reference_failure(
                        "rule dependency",
                        "A retained rule dependency needs its original declaration.",
                        function.span,
                    )
                })?;
                walk.original(
                    &origin.declaration,
                    origin.derivation,
                    &source,
                    function.span,
                )?;
                let piece = walk.join(&[
                    if function.lambda {
                        "expression"
                    } else {
                        canonical
                    },
                    ":",
                    &source,
                ])?;
                walk.budget.release(source.capacity());
                drop(source);
                walk.piece(piece)?;
                walk.referenced(view, function.span, function.span.range())?;
                walk.nodes(
                    view,
                    &[
                        Node::Type(&function.signature.result),
                        Node::Statements(&function.body),
                    ],
                )?;
                for (_, ty) in &function.signature.parameters {
                    walk.nodes(view, &[Node::Type(ty)])?;
                }
                for capture in &function.captures {
                    walk.lookup(owner.globals.len(), capture.name.len())?;
                    if owner.globals.contains_key(&capture.name) {
                        if let Some(constant) = owner.imported_headers.constant(&capture.name) {
                            walk.function(view, constant.initializer)?;
                        } else {
                            let key = walk.join(&["$init:", &capture.name])?;
                            walk.lookup(owner.names.len(), key.len())?;
                            let ordinal = *owner.names.get(&key).ok_or_else(|| {
                                interface_concepts::reference_failure(
                                    "rule initializer",
                                    "A captured constant needs its original checked initializer.",
                                    capture.span,
                                )
                            })?;
                            walk.budget.release(key.capacity());
                            drop(key);
                            walk.function(view, ordinal)?;
                        }
                    }
                }
            }
            Job::Type(view, name) => {
                let owner = view.checker();
                walk.step(1 + name.len().min("$Validated:".len()))?;
                if let Some(rule_name) = name.strip_prefix("$Validated:") {
                    walk.lookup(owner.rules.len(), rule_name.len())?;
                    if let Some(dependency) = owner.rules.get(rule_name) {
                        walk.function(view, dependency.function)?;
                    } else {
                        walk.lookup(owner.imported_headers.rules.len(), rule_name.len())?;
                        let dependency =
                            owner.imported_headers.rule(rule_name).ok_or_else(|| {
                                interface_concepts::reference_failure(
                                    "rule dependency",
                                    "A validation type keeps its original checked rule.",
                                    at,
                                )
                            })?;
                        if let Some(ordinal) = dependency.function {
                            walk.function(view, ordinal)?;
                        } else {
                            let mut found = false;
                            for original in store.views() {
                                for (ordinal, function) in
                                    original.checker().functions.iter().enumerate()
                                {
                                    walk.step(3)?;
                                    let Some(origin) = function
                                        .as_ref()
                                        .and_then(|function| function.source_origin.as_ref())
                                    else {
                                        continue;
                                    };
                                    if crate::package::local::LinkedSymbols::compare_key_with_work(
                                        &origin.declaration,
                                        &dependency.original.key,
                                        &mut |n| walk.step(n),
                                    )? == std::cmp::Ordering::Equal
                                        && origin.derivation == SourceDerivation::Body
                                    {
                                        found = true;
                                        walk.function(original, ordinal)?;
                                    }
                                }
                            }
                            if !found {
                                return Err(interface_concepts::reference_failure(
                                    "rule dependency",
                                    "The validation rule needs its original checked predicate.",
                                    dependency.original.declaration_span,
                                ));
                            }
                        }
                    }
                    walk.budget.release(name.capacity());
                    continue;
                }
                walk.lookup(owner.declarations.len(), name.len())?;
                walk.lookup(owner.aliases.len(), name.len())?;
                if let Some(declaration) = owner.declarations.get(&name) {
                    let canonical = owner
                        .fingerprint_identity(owner.declarations.get_key_value(&name).unwrap().0);
                    walk.name(owner.dependency_display(&name))?;
                    let source =
                        walk.source(owner, declaration.span(), declaration.span().range())?;
                    walk.original(
                        &owner
                            .standard_intrinsics
                            .declarations
                            .get(&name)
                            .ok_or_else(|| {
                                interface_concepts::reference_failure(
                                    "rule type dependency",
                                    "The declaration needs its original owner.",
                                    declaration.span(),
                                )
                            })?
                            .key,
                        SourceDerivation::Body,
                        &source,
                        declaration.span(),
                    )?;
                    let piece = walk.join(&["type ", canonical, ":", &source])?;
                    walk.budget.release(source.capacity());
                    drop(source);
                    walk.piece(piece)?;
                    match declaration {
                        Declaration::Record(record) => {
                            for field in &record.fields {
                                walk.source_types(view, &field.ty)?;
                            }
                        }
                        Declaration::Variant(variant) => {
                            for case in &variant.cases {
                                if let Some(ty) = &case.payload {
                                    walk.source_types(view, ty)?;
                                }
                            }
                        }
                    }
                } else if let Some(alias) = owner.aliases.get(&name) {
                    let canonical =
                        owner.fingerprint_identity(owner.aliases.get_key_value(&name).unwrap().0);
                    walk.step(
                        owner
                            .module
                            .tokens
                            .len()
                            .saturating_mul(6)
                            .saturating_add(1),
                    )?;
                    let range = owner.alias_range(alias);
                    let source = walk.source(owner, alias.name_span, range)?;
                    walk.original(
                        &owner
                            .standard_intrinsics
                            .declarations
                            .get(&name)
                            .ok_or_else(|| {
                                interface_concepts::reference_failure(
                                    "rule alias dependency",
                                    "The alias needs its original owner.",
                                    alias.name_span,
                                )
                            })?
                            .key,
                        SourceDerivation::Body,
                        &source,
                        alias.name_span,
                    )?;
                    let piece = walk.join(&["alias ", canonical, ":", &source])?;
                    walk.budget.release(source.capacity());
                    drop(source);
                    walk.piece(piece)?;
                    walk.source_types(view, &alias.target)?;
                } else if let Some(key) = owner
                    .imported_headers
                    .nominal(&name)
                    .map(|v| &v.concept.declaration)
                    .or_else(|| owner.imported_headers.alias(&name).map(|v| &v.original.key))
                {
                    let mut found = false;
                    for original in store.views() {
                        let original_checker = original.checker();
                        for (spelling, origin) in &original_checker.standard_intrinsics.declarations
                        {
                            walk.step(spelling.len().saturating_add(1))?;
                            let same = crate::package::local::LinkedSymbols::compare_key_with_work(
                                &origin.key,
                                key,
                                &mut |n| walk.step(n),
                            )? == std::cmp::Ordering::Equal;
                            walk.lookup(original_checker.declarations.len(), spelling.len())?;
                            walk.lookup(original_checker.aliases.len(), spelling.len())?;
                            if same
                                && (original_checker.declarations.contains_key(spelling)
                                    || original_checker.aliases.contains_key(spelling))
                            {
                                found = true;
                                walk.ty(original, spelling)?;
                            }
                        }
                    }
                    if !found {
                        return Err(interface_concepts::reference_failure(
                            "rule type dependency",
                            "A rule type dependency needs its exact original checked declaration.",
                            at,
                        ));
                    }
                }
                walk.budget.release(name.capacity());
            }
        }
    }
    let source = walk.source(
        checker,
        rule.declaration.span,
        rule.declaration.span.range(),
    )?;
    let piece = walk.join(&["rule:", &source])?;
    walk.budget.release(source.capacity());
    drop(source);
    walk.piece(piece)?;
    walk.vocabulary(checker, rule)?;
    let qualified = checker.fingerprint_identity(name);
    walk.step(qualified.len() + 1)?;
    let mut hash = Sha256::new();
    hash.update(b"Rava rule v0.1\0");
    hash.update(qualified.as_bytes());
    for piece in std::mem::take(&mut walk.pieces) {
        walk.step(piece.len() + 1)?;
        hash.update((piece.len() as u64).to_be_bytes());
        hash.update(piece.as_bytes());
        let bytes = piece.capacity();
        drop(piece);
        walk.budget.release(bytes);
    }
    walk.budget.reserve(64)?;
    let mut fingerprint = String::new();
    fingerprint
        .try_reserve_exact(64)
        .map_err(|_| walk.budget.failure(MAXIMUM + 1))?;
    walk.budget.reserve(fingerprint.capacity() - 64)?;
    write!(fingerprint, "{:x}", hash.finalize()).expect("admitted hash text");
    let mut dependencies = walk.budget.vector(walk.names.len())?;
    let mut metadata_bytes = fingerprint.capacity() + dependencies.capacity() * size_of::<String>();
    for name in std::mem::take(&mut walk.names) {
        walk.step(1)?;
        metadata_bytes += name.capacity();
        dependencies.push(name);
    }
    Ok(Fingerprint {
        fingerprint,
        dependencies,
        metadata_bytes,
        peak_metadata_bytes: walk.budget.peak() - retained,
    })
}

struct Fingerprint {
    fingerprint: String,
    dependencies: Vec<String>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}

pub(super) fn check_rules(
    checker: &mut Checker<'_>,
    store: &CheckedRowStore<'_>,
    retained: usize,
) -> Result<usize, Diagnostic> {
    let Some(first) = checker.rules.values().next() else {
        return Ok(0);
    };
    let at = first.declaration.span;
    let mut budget = Budget::package(MAXIMUM, at, "rule dependency metadata bytes");
    budget.reserve(retained + size_of::<Vec<String>>() + size_of::<Fingerprint>())?;
    let mut names = budget.vector(checker.rules.len())?;
    for name in checker.rules.keys() {
        budget.reserve(name.len())?;
        let mut copy = String::new();
        copy.try_reserve_exact(name.len())
            .map_err(|_| budget.failure(MAXIMUM + 1))?;
        budget.reserve(copy.capacity() - name.len())?;
        copy.push_str(name);
        names.push(copy);
    }
    for name in &names {
        let rule = &checker.rules[name];
        let old_bytes = rule.fingerprint.capacity()
            + rule.dependencies.capacity() * size_of::<String>()
            + rule
                .dependencies
                .iter()
                .map(String::capacity)
                .sum::<usize>();
        let result = collect(checker, name, rule, store, budget.used())?;
        budget.reserve(result.peak_metadata_bytes)?;
        budget.release(result.peak_metadata_bytes - result.metadata_bytes);
        let rule = checker
            .rules
            .get_mut(name)
            .expect("registered checked rule");
        rule.fingerprint = result.fingerprint;
        rule.dependencies = result.dependencies;
        budget.release(old_bytes);
    }
    Ok(budget.peak() - retained)
}
