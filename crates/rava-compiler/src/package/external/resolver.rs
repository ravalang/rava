use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Constraints = BTreeMap<PackageId, BTreeMap<(PackageName, Requirement), Constraint>>;
type Assignment<'a> = BTreeMap<PackageId, &'a Candidate>;
struct Prepared<'a> {
    request: &'a ResolveRequest,
    locals: BTreeMap<u32, &'a LocalSnapshot>,
    packages: BTreeMap<PackageId, &'a PackageCandidates>,
    compatibility: BTreeMap<ReleaseId, &'a CandidateCompatibility>,
    pins: BTreeMap<PackageId, ReleaseId>,
    observations: Vec<SourceObservation>,
}
#[derive(Default)]
struct Reachable {
    constraints: Constraints,
    edges: BTreeSet<SelectedEdge>,
    nodes: BTreeSet<NodeId>,
    standard: BTreeSet<String>,
    published_nodes: usize,
    published_modules: usize,
}

/// Resolve complete, admitted metadata using the fixed Design 62 limits.
pub fn resolve(request: &ResolveRequest) -> Result<Resolution, Box<Failure>> {
    resolve_with_attempt_limit(request, MAX_ATTEMPTS)
}
fn resolve_with_attempt_limit(
    request: &ResolveRequest,
    attempt_limit: usize,
) -> Result<Resolution, Box<Failure>> {
    let prepared = prepare(request)?;
    let mut attempts = 0;
    let (assignment, reachable) = search(&prepared, BTreeMap::new(), &mut attempts, attempt_limit)?;
    let standard_requirements: Vec<_> = reachable.standard.into_iter().collect();
    let semantic_context = SemanticContext {
        language_profile: request.language_profile.clone(),
        standard_bundle_digest: (!standard_requirements.is_empty())
            .then(|| request.expected_standard_bundle_digest.clone()),
    };
    Ok(Resolution {
        selected: assignment
            .into_values()
            .map(|candidate| SelectedRelease {
                release: candidate.release.clone(),
                publication: candidate.publication.clone(),
                yank_reason: (candidate.state == CandidateState::Yanked)
                    .then(|| candidate.state_reason.clone().unwrap_or_default()),
            })
            .collect(),
        edges: reachable.edges.into_iter().collect(),
        constraints: reachable
            .constraints
            .into_values()
            .flat_map(BTreeMap::into_values)
            .collect(),
        standard_requirements,
        semantic_context,
        source_observations: prepared.observations,
        candidate_attempts: attempts,
        selected_build_configuration_digest: request.selected_build_configuration_digest.clone(),
    })
}
fn limit(name: &'static str, observed: usize, maximum: usize) -> Result<(), Box<Failure>> {
    if observed > maximum {
        let mut failure = Failure::new(
            FailureKind::Limit,
            "package selection exceeded a budget; no complete selection was produced",
        );
        failure.budget = Some(ExhaustedBudget {
            name,
            maximum,
            observed,
        });
        Err(failure)
    } else {
        Ok(())
    }
}
fn safe_text(text: &str) -> bool {
    !text.is_empty() && text.len() <= 4096 && !text.chars().any(char::is_control)
}
fn reason(reason: &Option<String>) -> Result<(), Box<Failure>> {
    if reason.as_ref().is_some_and(|s| !safe_text(s)) {
        Err(Failure::new(
            FailureKind::InvalidInput,
            "metadata reason must be bounded display-safe text",
        ))
    } else {
        Ok(())
    }
}
fn domain(s: &str) -> bool {
    crate::package::manifest::domain_name(s)
}
fn names(names: &[String]) -> Result<(), Box<Failure>> {
    let mut seen = BTreeSet::new();
    for name in names {
        if !domain(name) {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "invalid module domain",
            ));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(Failure::new(
                FailureKind::NameCollision,
                "module names collide",
            ));
        }
    }
    Ok(())
}
fn manifest(value: &ManifestProjection, published: bool) -> Result<usize, Box<Failure>> {
    limit("manifest bytes", value.admitted_bytes, MAX_MANIFEST_BYTES)?;
    limit(
        "direct dependency edges",
        value.dependencies.len(),
        MAX_DIRECT_EDGES,
    )?;
    limit("manifest modules", value.modules.len(), MAX_MODULES)?;
    limit("manifest exports", value.exports.len(), MAX_MODULES)?;
    limit("standard selections", value.standard.len(), 64)?;
    if value.name.is_some() != value.version.is_some()
        || published && value.name.is_none()
        || value.name.is_none() && !value.exports.is_empty()
    {
        return Err(Failure::new(
            FailureKind::InvalidInput,
            "package name and version must be supplied together",
        ));
    }
    names(&value.modules)?;
    names(&value.exports)?;
    names(&value.standard)?;
    let modules: BTreeSet<_> = value.modules.iter().collect();
    if value.exports.iter().any(|domain| !modules.contains(domain)) {
        return Err(Failure::new(
            FailureKind::ModuleNotExported,
            "export must name a manifest-declared module",
        ));
    }
    let mut aliases = BTreeSet::new();
    let mut bytes = value
        .modules
        .iter()
        .chain(&value.exports)
        .chain(&value.standard)
        .map(String::len)
        .sum::<usize>();
    for dep in &value.dependencies {
        if !aliases.insert(dep.alias.as_str().to_ascii_lowercase()) {
            return Err(Failure::new(
                FailureKind::NameCollision,
                "dependency aliases collide",
            ));
        }
        bytes = bytes.saturating_add(dep.alias.as_str().len());
        match &dep.target {
            DependencyTarget::Published {
                package,
                name,
                requirement,
            } => {
                bytes = bytes.saturating_add(
                    package.source_id.as_str().len()
                        + package.package_key.as_str().len()
                        + name.as_str().len()
                        + requirement.to_string().len(),
                );
            }
            DependencyTarget::Local { .. } if published => {
                return Err(Failure::new(
                    FailureKind::InvalidInput,
                    "published dependencies must use stable package identities",
                ));
            }
            DependencyTarget::Local { .. } => {}
        }
    }
    limit("manifest projection bytes", bytes, MAX_MANIFEST_BYTES)?;
    Ok(value.admitted_bytes.max(bytes))
}
fn same_manifest(a: &ManifestProjection, b: &ManifestProjection) -> bool {
    a.name == b.name
        && a.version == b.version
        && a.modules == b.modules
        && a.exports == b.exports
        && a.standard == b.standard
        && a.admitted_bytes == b.admitted_bytes
        && a.dependencies.len() == b.dependencies.len()
        && a.dependencies
            .iter()
            .zip(&b.dependencies)
            .all(|(a, b)| a.alias == b.alias && a.target == b.target)
}
fn prepare(request: &ResolveRequest) -> Result<Prepared<'_>, Box<Failure>> {
    if !safe_text(&request.language_profile) {
        return Err(Failure::new(
            FailureKind::InvalidInput,
            "invalid language profile",
        ));
    }
    limit(
        "local snapshots",
        request.local_snapshots.len(),
        MAX_LOCAL_SNAPSHOTS,
    )?;
    limit("source snapshots", request.sources.len(), MAX_PACKAGE_IDS)?;
    limit(
        "compatibility records",
        request.compatibility.len(),
        MAX_CANDIDATES,
    )?;
    limit(
        "verified availability records",
        request.verified_available.len(),
        MAX_CANDIDATES,
    )?;
    let mut p = Prepared {
        request,
        locals: BTreeMap::new(),
        packages: BTreeMap::new(),
        compatibility: BTreeMap::new(),
        pins: BTreeMap::new(),
        observations: Vec::new(),
    };
    let mut metadata_bytes = 0usize;
    for local in &request.local_snapshots {
        metadata_bytes = metadata_bytes.saturating_add(
            manifest(&local.manifest, false).map_err(|f| f.at_node(NodeId::Local(local.node)))?,
        );
        if local.node != 0 && local.manifest.name.is_none() {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "local dependency requires a package name and version",
            ));
        }
        if p.locals.insert(local.node, local).is_some() {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "duplicate local discovery node",
            ));
        }
    }
    if !p.locals.contains_key(&0) {
        return Err(Failure::new(
            FailureKind::InputsMissing,
            "root local snapshot is missing",
        ));
    }
    validate_local_discovery(&p.locals)?;
    let mut sources: Vec<_> = request.sources.iter().collect();
    sources.sort_by_key(|s| &s.source_id);
    let mut known_sources = BTreeSet::new();
    let mut all_releases = BTreeSet::new();
    let mut candidate_count = 0usize;
    for source in sources {
        if !known_sources.insert(source.source_id.clone()) {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "duplicate source snapshot",
            ));
        }
        if !source.admitted {
            return Err(Failure::new(
                FailureKind::SourceNotAdmitted,
                "source snapshot has not passed authority admission",
            ));
        }
        if !safe_text(&source.observed_at) {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "invalid source observation time",
            ));
        }
        limit(
            "source package entries",
            source.packages.len(),
            MAX_PACKAGE_IDS,
        )?;
        let mut source_bytes = source.observed_at.len();
        let mut name_owners = BTreeMap::new();
        let mut packages: Vec<_> = source.packages.iter().collect();
        packages.sort_by_key(|p| &p.package);
        for package in packages {
            if package.package.source_id != source.source_id {
                return Err(Failure::new(
                    FailureKind::Integrity,
                    "package identity differs from its containing source",
                )
                .at(&package.package));
            }
            if p.packages
                .insert(package.package.clone(), package)
                .is_some()
            {
                return Err(Failure::new(
                    FailureKind::InvalidInput,
                    "duplicate package candidate list",
                )
                .at(&package.package));
            }
            limit(
                "unique package identities",
                p.packages.len(),
                MAX_PACKAGE_IDS,
            )?;
            limit(
                "candidates per package",
                package.candidates.len(),
                MAX_CANDIDATES_PER_PACKAGE,
            )?;
            candidate_count = candidate_count.saturating_add(package.candidates.len());
            limit("candidate records", candidate_count, MAX_CANDIDATES)?;
            let mut known_names = BTreeSet::new();
            for name in &package.names {
                if name_owners
                    .insert(name, &package.package)
                    .is_some_and(|owner| owner != &package.package)
                {
                    return Err(Failure::new(
                        FailureKind::Integrity,
                        "verified package name is bound to multiple package keys",
                    )
                    .at(&package.package));
                }
                source_bytes = source_bytes.saturating_add(name.as_str().len());
                limit("candidate metadata bytes", source_bytes, MAX_METADATA_BYTES)?;
                if !known_names.insert(name) {
                    return Err(Failure::new(
                        FailureKind::InvalidInput,
                        "duplicate verified package name",
                    )
                    .at(&package.package));
                }
            }
            if known_names.is_empty() {
                return Err(Failure::new(
                    FailureKind::InputsMissing,
                    "verified package name history is missing",
                )
                .at(&package.package));
            }
            let mut versions: BTreeMap<Version, &Candidate> = BTreeMap::new();
            let mut candidates: Vec<_> = package.candidates.iter().collect();
            candidates.sort_by_key(|c| &c.release);
            for candidate in candidates {
                if candidate.release.package != package.package
                    || candidate.publication.release != candidate.release
                    || candidate.publication.publisher.source_id != source.source_id
                {
                    return Err(Failure::new(
                        FailureKind::Integrity,
                        "candidate and publication identities disagree",
                    )
                    .at(&package.package));
                }
                if let Some(prior) = versions.insert(candidate.release.version.clone(), candidate) {
                    let identical = prior.release == candidate.release
                        && prior.manifest_digest == candidate.manifest_digest
                        && same_manifest(&prior.manifest, &candidate.manifest)
                        && prior.publication == candidate.publication
                        && prior.state == candidate.state
                        && prior.state_reason == candidate.state_reason;
                    return Err(Failure::new(
                        if identical {
                            FailureKind::InvalidInput
                        } else {
                            FailureKind::Integrity
                        },
                        "duplicate or contradictory release version",
                    )
                    .at(&package.package));
                }
                source_bytes = source_bytes.saturating_add(
                    manifest(&candidate.manifest, true).map_err(|mut f| {
                        f.release = Some(candidate.release.clone());
                        f.at(&package.package)
                    })?,
                );
                if candidate.manifest.version.as_ref() != Some(&candidate.release.version)
                    || !candidate
                        .manifest
                        .name
                        .as_ref()
                        .is_some_and(|name| known_names.contains(name))
                {
                    return Err(Failure::new(
                        FailureKind::Integrity,
                        "candidate manifest differs from verified release name or version",
                    )
                    .at(&package.package));
                }
                reason(&candidate.state_reason)?;
                if !safe_text(&candidate.publication.published_at) {
                    return Err(Failure::new(
                        FailureKind::InvalidInput,
                        "invalid publication time",
                    )
                    .at(&package.package));
                }
                source_bytes = source_bytes.saturating_add(
                    candidate.publication.published_at.len()
                        + candidate.state_reason.as_ref().map_or(0, String::len)
                        + 512,
                );
                all_releases.insert(candidate.release.clone());
            }
        }
        metadata_bytes =
            metadata_bytes.saturating_add(source_bytes.max(source.admitted_metadata_bytes));
        limit(
            "candidate metadata bytes",
            metadata_bytes,
            MAX_METADATA_BYTES,
        )?;
        p.observations.push(SourceObservation {
            source_id: source.source_id.clone(),
            snapshot_digest: source.snapshot_digest.clone(),
            trust_observation_digest: source.trust_observation_digest.clone(),
            observed_at: source.observed_at.clone(),
        });
    }
    limit(
        "candidate metadata bytes",
        metadata_bytes,
        MAX_METADATA_BYTES,
    )?;
    for compatibility in &request.compatibility {
        if compatibility.selected_build_configuration_digest
            != request.selected_build_configuration_digest
            || !all_releases.contains(&compatibility.release)
        {
            return Err(Failure::new(
                FailureKind::Integrity,
                "compatibility decision refers to another release or build configuration",
            )
            .at(&compatibility.release.package));
        }
        reason(&compatibility.reason)?;
        metadata_bytes = metadata_bytes
            .saturating_add(256 + compatibility.reason.as_ref().map_or(0, String::len));
        limit(
            "candidate metadata bytes",
            metadata_bytes,
            MAX_METADATA_BYTES,
        )?;
        if p.compatibility
            .insert(compatibility.release.clone(), compatibility)
            .is_some()
        {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "duplicate compatibility decision",
            )
            .at(&compatibility.release.package));
        }
    }
    for release in &all_releases {
        if !p.compatibility.contains_key(release) {
            return Err(Failure::new(
                FailureKind::InputsMissing,
                "candidate compatibility decision is missing",
            )
            .at(&release.package));
        }
    }
    if let Some(release) = request
        .verified_available
        .iter()
        .find(|r| !all_releases.contains(*r))
    {
        return Err(Failure::new(
            FailureKind::Integrity,
            "availability evidence refers to an unknown release",
        )
        .at(&release.package));
    }
    p.pins = pins(request)?;
    for (package, pin) in &p.pins {
        if p.packages.get(package).is_some_and(|records| {
            records.candidates.iter().any(|c| {
                c.release.version == pin.version && c.release.content_digest != pin.content_digest
            })
        }) {
            return Err(Failure::new(
                FailureKind::Integrity,
                "retained release content differs from the admitted immutable release",
            )
            .at(package));
        }
    }
    Ok(p)
}
fn validate_local_discovery(locals: &BTreeMap<u32, &LocalSnapshot>) -> Result<(), Box<Failure>> {
    let mut discovered = BTreeSet::from([0]);
    let mut queue = VecDeque::from([0]);
    while let Some(node) = queue.pop_front() {
        let mut deps: Vec<_> = locals[&node].manifest.dependencies.iter().collect();
        deps.sort_by_key(|d| &d.alias);
        for dep in deps {
            if let DependencyTarget::Local { node } = dep.target {
                if !locals.contains_key(&node) {
                    return Err(Failure::new(
                        FailureKind::InputsMissing,
                        "local dependency snapshot is missing",
                    ));
                }
                if discovered.insert(node) {
                    if node as usize != discovered.len() - 1 {
                        return Err(Failure::new(
                            FailureKind::InvalidInput,
                            "local nodes must follow canonical breadth-first discovery",
                        ));
                    }
                    queue.push_back(node);
                }
            }
        }
    }
    if discovered.len() != locals.len() {
        return Err(Failure::new(
            FailureKind::InvalidInput,
            "local snapshot is unreachable from the root",
        ));
    }
    let edges = locals
        .iter()
        .map(|(&node, local)| {
            (
                NodeId::Local(node),
                local
                    .manifest
                    .dependencies
                    .iter()
                    .filter_map(|d| match d.target {
                        DependencyTarget::Local { node } => Some(NodeId::Local(node)),
                        _ => None,
                    })
                    .collect(),
            )
        })
        .collect();
    validate_graph(&edges).map_err(|f| {
        graph_evidence(f, |node| match node {
            NodeId::Local(node) => locals.get(node).map(|local| &local.manifest),
            NodeId::Published(_) => None,
        })
    })
}
fn pins(request: &ResolveRequest) -> Result<BTreeMap<PackageId, ReleaseId>, Box<Failure>> {
    if matches!(request.selection, Selection::Fresh) {
        if request.previous.is_some() {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "fresh selection requires no previous graph",
            ));
        }
        return Ok(BTreeMap::new());
    }
    let previous = request.previous.as_ref().ok_or_else(|| {
        Failure::new(
            FailureKind::InputsMissing,
            "retaining or updating requires a previous graph",
        )
    })?;
    limit("previous selected packages", previous.len(), MAX_INSTANCES)?;
    let mut by_package = BTreeMap::new();
    for selected in previous {
        limit(
            "previous direct edges",
            selected.dependencies.len(),
            MAX_DIRECT_EDGES,
        )?;
        if by_package
            .insert(selected.release.package.clone(), selected)
            .is_some()
        {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "duplicate previous package selection",
            )
            .at(&selected.release.package));
        }
        let set: BTreeSet<_> = selected.dependencies.iter().collect();
        if set.len() != selected.dependencies.len() {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "duplicate previous dependency edge",
            )
            .at(&selected.release.package));
        }
    }
    let mut graph = BTreeMap::new();
    for (package, selected) in &by_package {
        if selected
            .dependencies
            .iter()
            .any(|d| !by_package.contains_key(d))
        {
            return Err(Failure::new(
                FailureKind::Integrity,
                "previous graph references an absent selection",
            )
            .at(package));
        }
        graph.insert(
            NodeId::Published(package.clone()),
            selected
                .dependencies
                .iter()
                .cloned()
                .map(NodeId::Published)
                .collect(),
        );
    }
    validate_graph(&graph)?;
    let mut unlocked = BTreeSet::new();
    if let Selection::Update { packages } = &request.selection {
        if packages.is_empty()
            || packages.windows(2).any(|w| w[0] >= w[1])
            || packages.iter().any(|p| !by_package.contains_key(p))
        {
            return Err(Failure::new(
                FailureKind::InvalidInput,
                "update packages must be a nonempty sorted unique subset of the previous graph",
            ));
        }
        let mut pending = packages.clone();
        while let Some(package) = pending.pop() {
            if unlocked.insert(package.clone()) {
                pending.extend(by_package[&package].dependencies.iter().cloned());
            }
        }
    }
    Ok(by_package
        .into_iter()
        .filter(|(p, _)| !unlocked.contains(p))
        .map(|(p, old)| (p, old.release.clone()))
        .collect())
}
/// Kahn's algorithm measures longest package depth without recursive graph walks.
fn validate_graph(graph: &BTreeMap<NodeId, Vec<NodeId>>) -> Result<(), Box<Failure>> {
    let mut incoming: BTreeMap<NodeId, usize> = graph.keys().cloned().map(|k| (k, 0)).collect();
    for children in graph.values() {
        for child in children {
            *incoming.entry(child.clone()).or_default() += 1;
        }
    }
    let mut ready: BTreeSet<_> = incoming
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(n, _)| n.clone())
        .collect();
    let mut depths: BTreeMap<NodeId, usize> = ready.iter().cloned().map(|n| (n, 1)).collect();
    let mut parents: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    let mut visited = 0;
    while let Some(node) = ready.pop_first() {
        visited += 1;
        let depth = depths[&node];
        limit("package dependency depth", depth, MAX_DEPTH).map_err(|f| {
            let mut path = vec![node.clone()];
            while let Some(parent) = parents.get(path.last().expect("path has node")) {
                path.push(parent.clone());
            }
            path.reverse();
            f.at_node(node.clone()).with_path(path)
        })?;
        for child in graph.get(&node).into_iter().flatten() {
            let child_depth = depths.entry(child.clone()).or_insert(1);
            if depth + 1 > *child_depth {
                *child_depth = depth + 1;
                parents.insert(child.clone(), node.clone());
            }
            let count = incoming.get_mut(child).expect("graph child admitted");
            *count -= 1;
            if *count == 0 {
                ready.insert(child.clone());
            }
        }
    }
    if visited != incoming.len() {
        let path = cycle_path(graph, &incoming);
        return Err(
            Failure::new(FailureKind::Cycle, "package dependencies contain a cycle")
                .at_node(path[0].clone())
                .with_path(path),
        );
    }
    Ok(())
}
/// An ordered iterative walk finds an actual cycle among Kahn's remaining nodes.
fn cycle_path(
    graph: &BTreeMap<NodeId, Vec<NodeId>>,
    incoming: &BTreeMap<NodeId, usize>,
) -> Vec<NodeId> {
    let mut finished = BTreeSet::new();
    for start in incoming.keys().filter(|node| incoming[*node] > 0) {
        if finished.contains(start) {
            continue;
        }
        let mut stack = vec![(start.clone(), false)];
        let mut path: Vec<NodeId> = Vec::new();
        let mut active = BTreeMap::new();
        while let Some((node, leaving)) = stack.pop() {
            if leaving {
                path.pop();
                active.remove(&node);
                finished.insert(node);
                continue;
            }
            if let Some(&position) = active.get(&node) {
                let mut cycle = path[position..].to_vec();
                let first = cycle
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, node)| *node)
                    .map(|(index, _)| index)
                    .expect("cycle has nodes");
                cycle.rotate_left(first);
                cycle.push(cycle[0].clone());
                return cycle;
            }
            if finished.contains(&node) {
                continue;
            }
            active.insert(node.clone(), path.len());
            path.push(node.clone());
            stack.push((node.clone(), true));
            let children: BTreeSet<_> = graph
                .get(&node)
                .into_iter()
                .flatten()
                .filter(|child| incoming[*child] > 0)
                .cloned()
                .collect();
            stack.extend(children.into_iter().rev().map(|child| (child, false)));
        }
    }
    unreachable!("Kahn's remaining graph contains a cycle")
}
fn target_node(target: &DependencyTarget) -> NodeId {
    match target {
        DependencyTarget::Local { node } => NodeId::Local(*node),
        DependencyTarget::Published { package, .. } => NodeId::Published(package.clone()),
    }
}
fn graph_evidence<'a>(
    mut failure: Box<Failure>,
    manifest: impl Fn(&NodeId) -> Option<&'a ManifestProjection>,
) -> Box<Failure> {
    for pair in failure.path.clone().windows(2) {
        if let Some(manifest) = manifest(&pair[0])
            && let Some(dependency) = manifest
                .dependencies
                .iter()
                .filter(|dependency| target_node(&dependency.target) == pair[1])
                .min_by_key(|dependency| &dependency.alias)
            && let Some(origin) = &dependency.origin
        {
            failure.source_evidence(origin);
        }
    }
    failure
}
fn selected_manifest<'a>(
    p: &Prepared<'a>,
    assignment: &Assignment<'a>,
    node: &NodeId,
) -> Option<&'a ManifestProjection> {
    match node {
        NodeId::Local(node) => p.locals.get(node).map(|local| &local.manifest),
        NodeId::Published(package) => assignment.get(package).map(|candidate| &candidate.manifest),
    }
}
fn node_evidence(
    mut failure: Box<Failure>,
    node: &NodeId,
    p: &Prepared<'_>,
    assignment: &Assignment<'_>,
    reachable: &Reachable,
) -> Box<Failure> {
    failure = failure.at_node(node.clone());
    if let NodeId::Published(package) = node {
        if let Some(candidate) = assignment.get(package) {
            failure.release = Some(candidate.release.clone());
        }
        failure = failure.evidence(
            reachable
                .constraints
                .get(package)
                .into_iter()
                .flat_map(|constraints| constraints.values().cloned()),
        );
    } else if let Some(edge) = reachable.edges.iter().find(|edge| &edge.to == node)
        && let Some(manifest) = selected_manifest(p, assignment, &edge.from)
        && let Some(dependency) = manifest
            .dependencies
            .iter()
            .find(|dependency| dependency.alias == edge.alias)
        && let Some(origin) = &dependency.origin
    {
        failure.source_evidence(origin);
    }
    failure
}
fn propagate(p: &Prepared<'_>, assignment: &Assignment<'_>) -> Result<Reachable, Box<Failure>> {
    let mut r = Reachable::default();
    let mut queue = VecDeque::from([(NodeId::Local(0), Vec::<Alias>::new())]);
    let mut graph = BTreeMap::new();
    // FIFO plus alias sorting chooses a shortest path, then lexicographic aliases.
    while let Some((node, path)) = queue.pop_front() {
        if !r.nodes.insert(node.clone()) {
            continue;
        }
        if matches!(&node, NodeId::Published(_)) {
            r.published_nodes += 1;
            // Every published PackageId is distinct and the graph has one local
            // root. Other local identities are established after selection.
            limit(
                "selected package instances",
                r.published_nodes + 1,
                MAX_INSTANCES,
            )
            .map_err(|f| node_evidence(f, &node, p, assignment, &r))?;
        }
        let manifest = match &node {
            NodeId::Local(node) => &p.locals[node].manifest,
            NodeId::Published(package) => match assignment.get(package) {
                Some(c) => &c.manifest,
                None => continue,
            },
        };
        if matches!(&node, NodeId::Published(_)) {
            r.published_modules += manifest.modules.len();
            limit(
                "selected nonstandard modules",
                r.published_modules,
                MAX_MODULES,
            )
            .map_err(|f| node_evidence(f, &node, p, assignment, &r))?;
        }
        r.standard.extend(manifest.standard.iter().cloned());
        limit("selected standard requirements", r.standard.len(), 64)
            .map_err(|f| node_evidence(f, &node, p, assignment, &r))?;
        let mut dependencies: Vec<_> = manifest.dependencies.iter().collect();
        dependencies.sort_by_key(|d| &d.alias);
        let mut children = Vec::new();
        for dependency in dependencies {
            let mut child_path = path.clone();
            child_path.push(dependency.alias.clone());
            let target = match &dependency.target {
                DependencyTarget::Local { node } => NodeId::Local(*node),
                DependencyTarget::Published {
                    package,
                    name,
                    requirement,
                } => {
                    let constraint = Constraint {
                        package: package.clone(),
                        name: name.clone(),
                        requirement: requirement.clone(),
                        path: child_path.clone(),
                        origin: dependency.origin.clone(),
                    };
                    let constraints = r.constraints.entry(package.clone()).or_default();
                    let key = (name.clone(), requirement.clone());
                    match constraints.get(&key) {
                        Some(old)
                            if (old.path.len(), &old.path)
                                <= (constraint.path.len(), &constraint.path) => {}
                        _ => {
                            constraints.insert(key, constraint);
                        }
                    }
                    NodeId::Published(package.clone())
                }
            };
            r.edges.insert(SelectedEdge {
                from: node.clone(),
                alias: dependency.alias.clone(),
                to: target.clone(),
            });
            limit("selected dependency edges", r.edges.len(), MAX_EDGES).map_err(|f| {
                let mut failure = node_evidence(f, &node, p, assignment, &r);
                if let Some(origin) = &dependency.origin {
                    failure.source_evidence(origin);
                }
                failure
            })?;
            children.push(target.clone());
            queue.push_back((target, child_path));
        }
        graph.insert(node, children);
    }
    validate_graph(&graph)
        .map_err(|f| graph_evidence(f, |node| selected_manifest(p, assignment, node)))?;
    for (package, constraints) in &r.constraints {
        let records = p.packages.get(package).ok_or_else(|| {
            Failure::new(
                FailureKind::InputsMissing,
                "needed package candidate list is missing",
            )
            .at(package)
            .evidence(constraints.values().cloned())
        })?;
        if !records.complete {
            return Err(Failure::new(
                FailureKind::InputsMissing,
                "needed package candidate list is incomplete",
            )
            .at(package)
            .evidence(constraints.values().cloned()));
        }
        if constraints
            .values()
            .any(|c| !records.names.contains(&c.name))
        {
            return Err(Failure::new(
                FailureKind::Integrity,
                "dependency name is absent from the pinned package's verified name history",
            )
            .at(package)
            .evidence(constraints.values().cloned()));
        }
        if let Some(candidate) = assignment.get(package)
            && constraints
                .values()
                .any(|c| !c.requirement.matches(&candidate.release.version))
        {
            return Err(conflict(p, package, constraints.values().cloned()));
        }
    }
    Ok(r)
}
fn conflict(
    p: &Prepared<'_>,
    package: &PackageId,
    origins: impl Iterator<Item = Constraint>,
) -> Box<Failure> {
    let mut failure = Failure::new(
        FailureKind::Conflict,
        "package requirements have no permitted complete selection",
    )
    .at(package)
    .evidence(origins);
    if let Some(pin) = p.pins.get(package) {
        failure.release = Some(pin.clone());
        if matches!(p.request.selection, Selection::Update { .. }) {
            failure.additional_update = Some(package.clone());
        }
    }
    failure
}
fn search<'a>(
    p: &Prepared<'a>,
    assignment: Assignment<'a>,
    attempts: &mut usize,
    attempt_limit: usize,
) -> Result<(Assignment<'a>, Reachable), Box<Failure>> {
    let reachable = propagate(p, &assignment)?;
    let Some((package, requirements)) = reachable
        .constraints
        .iter()
        .find(|(package, _)| !assignment.contains_key(*package))
    else {
        return Ok((assignment, reachable));
    };
    let package = package.clone();
    let requirements: Vec<_> = requirements.values().cloned().collect();
    // Recursive frames retain only this decision's constraints. The full
    // propagated graph is reconstructed per attempt and released here.
    drop(reachable);
    let records = p.packages[&package];
    let pin = p.pins.get(&package);
    if let Some(pin) = pin {
        let pinned = records
            .candidates
            .iter()
            .find(|c| c.release == *pin)
            .ok_or_else(|| {
                Failure::new(
                    FailureKind::InputsMissing,
                    "retained release metadata is missing",
                )
                .at(&package)
                .evidence(requirements.iter().cloned())
            })?;
        if pinned.state == CandidateState::Blocked {
            let mut failure = Failure::new(FailureKind::Integrity, "retained release is blocked")
                .at(&package)
                .evidence(requirements.iter().cloned());
            failure.release = Some(pin.clone());
            failure.safe_reason = pinned.state_reason.clone();
            failure.candidate_state = Some(pinned.state.clone());
            return Err(failure);
        }
    }
    let mut candidates: Vec<_> = records.candidates.iter().collect();
    candidates.sort_by(|a, b| b.release.version.cmp(&a.release.version));
    let mut first_rejection = None;
    let mut context_rejection = None;
    let mut state_rejection = None;
    for candidate in candidates {
        if pin.is_some_and(|pin| candidate.release != *pin)
            || requirements
                .iter()
                .any(|c| !c.requirement.matches(&candidate.release.version))
        {
            continue;
        }
        let compatibility = p.compatibility[&candidate.release];
        if compatibility.state == CompatibilityState::Unsupported {
            let mut failure = Failure::new(
                FailureKind::UnsupportedContext,
                "matching release does not support the selected build configuration",
            )
            .at(&package)
            .evidence(requirements.iter().cloned());
            failure.release = Some(candidate.release.clone());
            failure.safe_reason = compatibility.reason.clone();
            context_rejection.get_or_insert(failure);
            continue;
        }
        let explicit_exact = requirements.iter().any(|c| c.requirement.is_exact());
        let state_message = match candidate.state {
            CandidateState::Blocked => Some("matching release is blocked"),
            CandidateState::Withheld
                if !p.request.verified_available.contains(&candidate.release) =>
            {
                Some("matching release payload is withheld and verified availability is missing")
            }
            CandidateState::Yanked if pin.is_none() && !explicit_exact => {
                Some("matching release is yanked and requires an exact requirement or retained pin")
            }
            _ => None,
        };
        if let Some(message) = state_message {
            let mut failure = conflict(p, &package, requirements.iter().cloned());
            failure.message = message;
            failure.release = Some(candidate.release.clone());
            failure.candidate_state = Some(candidate.state.clone());
            failure.safe_reason = candidate.state_reason.clone();
            state_rejection.get_or_insert(failure);
            continue;
        }
        *attempts += 1;
        limit("candidate attempts", *attempts, attempt_limit)
            .map_err(|f| f.at(&package).evidence(requirements.iter().cloned()))?;
        let mut next = assignment.clone();
        next.insert(package.clone(), candidate);
        match search(p, next, attempts, attempt_limit) {
            Ok(result) => return Ok(result),
            Err(failure)
                if matches!(
                    failure.kind,
                    FailureKind::Conflict | FailureKind::Cycle | FailureKind::UnsupportedContext
                ) =>
            {
                first_rejection.get_or_insert(failure);
            }
            Err(failure) => return Err(failure),
        }
    }
    Err(first_rejection
        .or(context_rejection)
        .or(state_rejection)
        .unwrap_or_else(|| conflict(p, &package, requirements.iter().cloned())))
}

#[cfg(test)]
pub(super) fn resolve_limited(
    request: &ResolveRequest,
    attempts: usize,
) -> Result<Resolution, Box<Failure>> {
    resolve_with_attempt_limit(request, attempts.min(MAX_ATTEMPTS))
}
