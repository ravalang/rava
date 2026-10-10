use super::*;

#[derive(Clone, Copy)]
pub(in super::super) enum SourceAccess<'a> {
    Construct,
    Fields,
    Field(&'a str),
    Cases,
}

impl Checker<'_> {
    fn source_owner(
        &self,
        name: &str,
        declaration: &Declaration,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        match self.standard_intrinsics.source_ownership()? {
            Some(table) => {
                let key = self.concept_key(name, declaration)?;
                Ok(table.owner(at.file(), at.revision()) == Some(&key.module))
            }
            // Existing module-only helpers do not claim new concept authority.
            None => Ok(!declaration.owner_construction()
                && declaration.span().file() == at.file()
                && declaration.span().revision() == at.revision()),
        }
    }

    pub(in super::super) fn source_access(
        &self,
        ty: &Ty,
        operation: SourceAccess<'_>,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        let resolved = self.solver.resolve_checked(ty, at)?;
        let Ty::Named(name, _) = &resolved else {
            return Ok(false);
        };
        let (owner, denied, declared_at) = if let Some(declaration) = self.declarations.get(name) {
            let owner = self.source_owner(name, declaration, at)?;
            let public = self.standard_intrinsics.declarations.get(name).map_or_else(
                || self.module.public.contains(&format!("type:{name}")),
                |origin| origin.public,
            );
            let denied = !public
                || declaration.closed()
                || match operation {
                    SourceAccess::Construct => declaration.owner_construction(),
                    SourceAccess::Field(field) => {
                        matches!(declaration, Declaration::Record(r) if r.fields.iter().any(|f| f.name == field && f.private_span.is_some()))
                    }
                    SourceAccess::Fields | SourceAccess::Cases => false,
                };
            let declared_at = match declaration {
                Declaration::Record(r) => r.name_span,
                Declaration::Variant(v) => v.name_span,
            };
            (owner, denied, declared_at)
        } else if let Some(imported) = self.imported_headers.nominal(name) {
            let invalid = |detail| interface_concepts::reference_failure(name, detail, at);
            let table = self
                .standard_intrinsics
                .source_ownership()?
                .ok_or_else(|| {
                    invalid("An imported concept needs its admitted original source ownership.")
                })?;
            let concept = &imported.concept;
            let kind = match &concept.members {
                CheckedMembers::Record(_) => SymbolKind::Record,
                CheckedMembers::Variant(_) => SymbolKind::Variant,
            };
            let origin = self
                .standard_intrinsics
                .declarations
                .get(name)
                .ok_or_else(|| {
                    invalid("An imported concept needs its exact receiving declaration identity.")
                })?;
            if origin.key != concept.declaration
                || origin.public != imported.public
                || concept.declaration.kind != kind
                || !table
                    .declaration(&concept.declaration)
                    .is_some_and(|original| {
                        original.kind() == kind
                            && original.declaration_span() == concept.declaration_span
                    })
            {
                return Err(invalid(
                    "Imported access keeps the original nominal kind, owner, visibility and declaration span.",
                ));
            }
            let owner = table.owner(at.file(), at.revision()) == Some(&concept.declaration.module);
            let denied = !imported.public
                || concept.representation == Representation::Closed
                || match operation {
                    SourceAccess::Construct => concept.construction == Construction::Owner,
                    SourceAccess::Field(field) => matches!(
                        &concept.members,
                        CheckedMembers::Record(fields) if fields.iter().any(|f| f.name == field && f.access == MemberAccess::Owner)
                    ),
                    SourceAccess::Fields | SourceAccess::Cases => false,
                };
            (owner, denied, imported.name_span)
        } else {
            if self
                .standard_intrinsics
                .declarations
                .get(name)
                .is_some_and(|origin| {
                    matches!(origin.key.kind, SymbolKind::Record | SymbolKind::Variant)
                })
            {
                return Err(interface_concepts::reference_failure(
                    name,
                    "Imported source access needs its complete installed checked concept.",
                    at,
                ));
            }
            return Ok(false);
        };
        if owner {
            return Ok(true);
        }
        if !denied {
            return Ok(false);
        }
        let operation = match operation {
            SourceAccess::Construct => "construct this value",
            SourceAccess::Fields | SourceAccess::Field(_) => "read this representation",
            SourceAccess::Cases => "construct or match these cases",
        };
        let presentation = presentation::Presentation::prepare(
            self.presentation_context(),
            at,
            &[&resolved],
            &[name],
        )?;
        let mut evidence = Explanation::new(Reason::PackagePrivate);
        evidence.fact(
            FactValue::Name {
                spelling: presentation.name(name)?,
                namespace: "type".into(),
            },
            Some(at),
        );
        evidence.fact(
            FactValue::Requirement {
                rule: "R065".into(),
                detail: format!("Only the defining module may {operation}."),
            },
            Some(at),
        );
        let mut diagnostic = issue(
            "E_PRIVATE",
            "R065",
            presentation.text(format_args!(
                "{} keeps this representation inside its declaring module.",
                presentation.ty(&resolved)?
            ))?,
            at,
        )
        .explained(evidence);
        diagnostic.labels.push(rava_source::Label {
            span: declared_at,
            primary: false,
            message: "The type is declared here.".into(),
        });
        diagnostic
            .notes
            .push("Pass the whole value to a public operation supplied by its module.".into());
        Err(diagnostic)
    }

    pub(in super::super) fn source_construction(
        &self,
        ty: &Ty,
        at: Span,
    ) -> Result<Vec<(String, Ty, Span)>, Diagnostic> {
        self.source_access(ty, SourceAccess::Construct, at)?;
        self.fields(ty, at)
    }

    pub(in super::super) fn source_field_access(
        &self,
        ty: &Ty,
        field: &str,
        at: Span,
    ) -> Result<(), Diagnostic> {
        self.source_access(ty, SourceAccess::Field(field), at)
            .map(|_| ())
    }

    pub(in super::super) fn source_cases(
        &self,
        ty: &Ty,
        at: Span,
    ) -> Result<Vec<(String, Option<Ty>)>, Diagnostic> {
        self.source_access(ty, SourceAccess::Cases, at)?;
        self.cases(ty, at)
    }

    pub(in super::super) fn source_case_visible(&self, name: &str, at: Span) -> bool {
        // This predicate is used only for name candidates: no fresh type variables
        // are needed to decide the canonical declaration's source access.
        self.source_access(&Ty::Named(name.into(), vec![]), SourceAccess::Cases, at)
            .is_ok()
    }

    pub(in super::super) fn filter_source_fields(
        &self,
        ty: &Ty,
        at: Span,
    ) -> Result<Vec<(String, Ty, Span)>, Diagnostic> {
        let owner = self.source_access(ty, SourceAccess::Fields, at)?;
        let mut fields = self.fields(ty, at)?;
        if !owner && let Ty::Named(name, _) = self.solver.resolve_checked(ty, at)? {
            if let Some(concept) = self.checked_concept(&name)
                && let CheckedMembers::Record(record) = &concept.members
            {
                fields.retain(|(name, _, _)| {
                    record
                        .iter()
                        .any(|f| f.name == *name && f.access == MemberAccess::Public)
                });
            } else if let Some(Declaration::Record(record)) = self.declarations.get(&name) {
                fields.retain(|(name, _, _)| {
                    record
                        .fields
                        .iter()
                        .any(|f| f.name == *name && f.private_span.is_none())
                });
            }
        }
        Ok(fields)
    }

    pub(in super::super) fn may_show_representation(&self, ty: &Ty, at: Span) -> bool {
        let Ty::Named(name, _) = ty else {
            return true;
        };
        if let Some(concept) = self.checked_concept(name) {
            return self
                .source_access(ty, SourceAccess::Fields, at)
                .is_ok_and(|owner| owner || concept.construction != Construction::Owner);
        }
        let Some(declaration) = self.declarations.get(name) else {
            return true;
        };
        self.source_owner(name, declaration, at).unwrap_or(false)
            || !declaration.owner_construction()
                && self.source_access(ty, SourceAccess::Fields, at).is_ok()
    }
}
