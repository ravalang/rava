use super::*;
fn lengths(budget: &mut Budget, values: &[&String]) -> Result<(), Diagnostic> {
    for value in values {
        budget.add(value.capacity())?;
    }
    Ok(())
}
fn use_source(
    classes: &mut [SourceClass],
    index: usize,
    class: SourceClass,
) -> Result<(), Diagnostic> {
    let at = classes
        .get_mut(index)
        .ok_or_else(|| invalid("A captured source reference is outside its source table."))?;
    require(
        *at == SourceClass::Unused,
        "Every captured physical source has one manifest or module role.",
    )?;
    *at = class;
    Ok(())
}
impl Capture2 {
    pub(super) fn admit(
        &self,
        configuration: &CheckedConfiguration,
        retained_metadata_bytes: usize,
    ) -> Result<Admission, Diagnostic> {
        require(
            self.schema == "rava.compiler-input"
                && self.version == 2
                && self.identity_profile == "resolved-v2",
            "The capture schema or identity profile differs.",
        )?;
        require(
            self.compiler_digest == rava_stdlib::COMPILER_DIGEST
                && self.bundle_digest == rava_stdlib::BUNDLE_DIGEST,
            "The capture belongs to a different compiler or Standard bundle.",
        )?;
        require(
            self.configuration.canonical.as_bytes() == configuration.canonical_bytes()
                && self.configuration.digest == configuration.digest().as_str()
                && self.configuration.catalog_digest == configuration.catalog().digest().as_str(),
            "The capture requires its exact retained Configuration and catalog.",
        )?;
        require(
            self.root.len() <= MAX_NAME && !self.root.contains(&0),
            "The captured root pathname is invalid or too large.",
        )?;
        require(
            self.sources.len() <= MAX_SOURCES && self.standard.len() <= 64,
            "The capture source or Standard row count exceeds its limit.",
        )?;
        require(
            self.project.is_some() != self.standalone.is_some(),
            "A capture has exactly one project or standalone source.",
        )?;
        let mut budget = Budget::new(retained_metadata_bytes)?;
        budget.add(size_of::<Self>())?;
        budget.add(self.root.capacity())?;
        lengths(
            &mut budget,
            &[
                &self.schema,
                &self.identity_profile,
                &self.compiler_digest,
                &self.bundle_digest,
                &self.configuration.canonical,
                &self.configuration.digest,
                &self.configuration.catalog_digest,
            ],
        )?;
        budget.add(
            self.sources
                .capacity()
                .saturating_mul(size_of::<Original>()),
        )?;
        budget.add(
            self.standard
                .capacity()
                .saturating_mul(size_of::<Standard>()),
        )?;
        for source in &self.sources {
            require(
                source.name.len() <= MAX_NAME && valid_digest(&source.digest),
                "A captured source name or digest is invalid.",
            )?;
            lengths(&mut budget, &[&source.name, &source.digest])?;
        }
        if let Some(project) = &self.project {
            require(
                project.root == 0
                    && !project.nodes.is_empty()
                    && project.nodes.len() <= MAX_NODES
                    && project.edges.len() <= 4096,
                "The captured project needs a bounded rooted node and edge inventory.",
            )?;
            budget.add(project.nodes.capacity().saturating_mul(size_of::<Node>()))?;
            budget.add(project.edges.capacity().saturating_mul(size_of::<Edge>()))?;
            budget.add(project.graph.capacity())?;
            for (index, node) in project.nodes.iter().enumerate() {
                require(
                    node.id as usize == index
                        && node.files.len() <= 256
                        && valid_digest(&node.input_digest)
                        && valid_digest(&node.instance),
                    "Captured nodes require dense IDs and checked digest fields.",
                )?;
                lengths(&mut budget, &[&node.input_digest, &node.instance])?;
                budget.add(node.files.capacity().saturating_mul(size_of::<File>()))?;
                let manifest = self.sources.get(node.manifest).ok_or_else(|| {
                    invalid("A captured manifest reference is outside its source table.")
                })?;
                budget.add(manifest.text.capacity())?;
                let mut previous: Option<&str> = None;
                for file in &node.files {
                    require(
                        file.path.len() <= MAX_NAME
                            && previous.is_none_or(|p| p < file.path.as_str()),
                        "Captured file paths are bounded, sorted and unique.",
                    )?;
                    previous = Some(&file.path);
                    budget.add(file.path.capacity())?;
                }
            }
            let mut previous = None;
            for edge in &project.edges {
                require(
                    (edge.from as usize) < project.nodes.len()
                        && (edge.to as usize) < project.nodes.len()
                        && edge.alias.len() <= 4096
                        && previous.is_none_or(|p| p < (edge.from, edge.alias.as_str())),
                    "Captured edges require valid nodes and sorted unique caller aliases.",
                )?;
                previous = Some((edge.from, edge.alias.as_str()));
                budget.add(edge.alias.capacity())?;
            }
        }
        if let Some(standalone) = &self.standalone
            && let Some(domain) = &standalone.domain
        {
            require(
                domain.len() <= MAX_NAME,
                "The captured standalone domain is too large.",
            )?;
            budget.add(domain.capacity())?;
        }
        let mut previous: Option<&str> = None;
        for standard in &self.standard {
            require(
                standard.domain.len() <= MAX_NAME
                    && standard.path.len() <= MAX_NAME
                    && previous.is_none_or(|p| p < standard.domain.as_str()),
                "Captured Standard modules have bounded sorted unique domains.",
            )?;
            previous = Some(&standard.domain);
            lengths(&mut budget, &[&standard.domain, &standard.path])?;
        }
        // The complete borrowed record tree and manifest payloads are admitted
        // before constructing the classification index over those live records.
        let total_text = self.sources.iter().fold(0usize, |bytes, row| {
            bytes.saturating_add(row.text.capacity())
        });
        require(
            total_text <= MAX_METADATA + MAX_PROJECT + MAX_STANDARD,
            "The captured source arenas exceed their aggregate limit.",
        )?;
        let mut classes = budget.vector(self.sources.len())?;
        classes.resize(self.sources.len(), SourceClass::Unused);
        if let Some(project) = &self.project {
            for node in &project.nodes {
                use_source(&mut classes, node.manifest, SourceClass::Manifest)?;
                for file in &node.files {
                    use_source(&mut classes, file.source, SourceClass::Project)?;
                }
            }
        }
        if let Some(standalone) = &self.standalone {
            use_source(&mut classes, standalone.source, SourceClass::Project)?;
        }
        for standard in &self.standard {
            use_source(&mut classes, standard.source, SourceClass::Standard)?;
        }
        let mut project_bytes = 0usize;
        let mut standard_bytes = 0usize;
        let mut previous = None;
        for (index, (source, class)) in self.sources.iter().zip(&classes).enumerate() {
            require(
                source.id == index
                    && source.original.file != 0
                    && previous.is_none_or(|p| p < source.original),
                "Captured sources require dense IDs and sorted unique original revisions.",
            )?;
            previous = Some(source.original);
            match class {
                SourceClass::Unused => {
                    return Err(invalid(
                        "Every captured source must be used by the capture.",
                    ));
                }
                SourceClass::Manifest => {}
                SourceClass::Project => {
                    project_bytes = project_bytes.saturating_add(source.text.capacity());
                    require(
                        project_bytes <= MAX_PROJECT,
                        "The physical project sources exceed 16 MiB.",
                    )?;
                }
                SourceClass::Standard => {
                    standard_bytes = standard_bytes.saturating_add(source.text.capacity());
                    require(
                        standard_bytes <= MAX_STANDARD,
                        "The Standard sources exceed 4 MiB.",
                    )?;
                }
            }
        }
        for source in &self.sources {
            require(
                digest_matches(source.text.as_bytes(), &source.digest),
                "The captured source digest differs from its original bytes.",
            )?;
        }
        let index_bytes = classes.capacity() * size_of::<SourceClass>();
        Ok(Admission {
            metadata: budget.used - index_bytes - retained_metadata_bytes,
            peak_metadata: budget.used - retained_metadata_bytes,
            classes,
        })
    }
}

fn digest_matches(bytes: &[u8], expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut encoded = [0u8; 64];
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, byte) in digest.iter().copied().enumerate() {
        encoded[index * 2] = HEX[usize::from(byte >> 4)];
        encoded[index * 2 + 1] = HEX[usize::from(byte & 15)];
    }
    encoded == expected.as_bytes()
}
