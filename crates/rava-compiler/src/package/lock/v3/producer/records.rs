use super::*;
pub(super) struct Json<'a>(pub &'a Value, pub usize);
impl Record for Json<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        if self.1 > 128 {
            return Err(Error::Limit);
        }
        match self.0 {
            Value::Null => w.bytes(b"null"),
            Value::Bool(v) => w.bytes(if *v { b"true" } else { b"false" }),
            Value::String(v) => w.string(v),
            Value::Number(v) => {
                if let Some(v) = v.as_u64() {
                    v.write(w)
                } else if let Some(v) = v.as_i64() {
                    w.bytes(b"-")?;
                    v.unsigned_abs().write(w)
                } else {
                    Err(Error::Number)
                }
            }
            Value::Array(v) => w.array(v.iter().map(|v| Json(v, self.1 + 1))),
            Value::Object(v) => {
                w.bytes(b"{")?;
                let mut previous: Option<&str> = None;
                for (key, value) in v {
                    if !key.is_ascii() || previous.is_some_and(|p| p >= key.as_str()) {
                        return Err(Error::Key);
                    }
                    if previous.is_some() {
                        w.bytes(b",")?
                    }
                    w.string(key)?;
                    w.bytes(b":")?;
                    Json(value, self.1 + 1).write(w)?;
                    previous = Some(key);
                }
                w.bytes(b"}")
            }
        }
    }
}
struct Raw<'a>(&'a [u8]);
impl Record for Raw<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.bytes(self.0)
    }
}
struct Empty;
impl Record for Empty {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.bytes(b"[]")
    }
}
pub(super) struct Context<'a>(pub &'a SemanticContext);
impl Record for Context<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            ("language_profile", &self.0.language_profile),
            (
                "standard_bundle_digest",
                &self.0.standard_bundle_digest.as_ref().map(Digest::as_str),
            ),
        ])
    }
}
pub(super) struct Family<'a> {
    pub build: CanonicalValue<'a>,
    pub context: &'a Context<'a>,
}
impl Record for Family<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            ("build", &Raw(self.build.canonical_bytes())),
            ("semantic_context", self.context),
        ])
    }
}
pub(super) struct SourceContext<'a> {
    pub row: Option<CanonicalValue<'a>>,
    pub context: &'a Context<'a>,
}
impl Record for SourceContext<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            ("row", &self.row.map(|row| Raw(row.canonical_bytes()))),
            ("semantic_context", self.context),
        ])
    }
}
pub(super) struct SourceIndex<'a>(pub &'a Input<'a>);
impl Record for SourceIndex<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            (
                "files",
                &IdentityFiles {
                    modules: self.0.captured.files(),
                    native: self.0.captured.native(),
                },
            ),
            (
                "manifest_digest",
                &self.0.normalized.manifest_digest().as_str(),
            ),
        ])
    }
}
struct InputIndex<'a>(&'a Input<'a>);
impl Record for InputIndex<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            (
                "files",
                &IdentityFiles {
                    modules: self.0.captured.files(),
                    native: self.0.captured.native(),
                },
            ),
            ("generated", &Empty),
            ("instance", &self.0.normalized.instance_digest().as_str()),
            (
                "manifest_digest",
                &self.0.normalized.manifest_digest().as_str(),
            ),
        ])
    }
}
struct Module<'a>(&'a ModuleId);
impl Record for Module<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Owner<'a>(&'a str);
        impl Record for Owner<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[("instance", &self.0), ("kind", &"local")])
            }
        }
        let ModuleOwner::Local { instance } = &self.0.owner else {
            return Err(Error::Key);
        };
        w.object(&[
            ("domain", &self.0.domain),
            ("owner", &Owner(instance.as_str())),
        ])
    }
}
struct SelectedRow<'a>(&'a Selected<'a>);
impl Record for SelectedRow<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        // Source digest is already authenticated by the checked content graph.
        w.object(&[
            ("module", &Module(self.0.module)),
            ("path", &self.0.unit.path),
            ("source_digest", &self.0.digest),
        ])
    }
}
pub(super) struct CommonInterface<'a> {
    pub interfaces: &'a BTreeMap<ModuleIdentity, Value>,
    pub contracts: Option<&'a [AdmittedModule]>,
    pub instance: &'a Digest,
}
impl Record for CommonInterface<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        if let Some(contracts) = self.contracts {
            struct CheckedRow<'a>(&'a str, &'a [u8]);
            impl Record for CheckedRow<'_> {
                fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                    let bytes = self.1.strip_suffix(b"\n").ok_or(Error::Key)?;
                    w.object(&[("domain", &self.0), ("interface", &Raw(bytes))])
                }
            }
            return w.array(
                contracts
                    .iter()
                    .filter_map(|contract| match contract.owner() {
                        ModuleIdentity::Local { instance, domain }
                            if instance == self.instance.as_str() =>
                        {
                            Some(CheckedRow(domain, contract.canonical_bytes()))
                        }
                        _ => None,
                    }),
            );
        }
        struct Row<'a>(&'a str, &'a Value);
        impl Record for Row<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[("domain", &self.0), ("interface", &Json(self.1, 0))])
            }
        }
        w.array(self.interfaces.iter().filter_map(|(owner, v)| match owner {
            ModuleIdentity::Local { instance, domain } if instance == self.instance.as_str() => {
                Some(Row(domain, v))
            }
            _ => None,
        }))
    }
}
struct StandardRow<'a>(&'a Standard<'a>);
impl Record for StandardRow<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            ("dependencies", &self.0.entry.dependencies),
            ("domain", &self.0.unit.domain),
            ("interface_digest", &self.0.interface_digest.as_str()),
            ("path", &self.0.entry.path),
            ("source_digest", &self.0.entry.sha256),
        ])
    }
}
struct StandardInputs<'a>(&'a [Standard<'a>]);
impl Record for StandardInputs<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        if self.0.is_empty() {
            return w.bytes(b"null");
        }
        struct Modules<'a>(&'a [Standard<'a>]);
        impl Record for Modules<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.array(self.0.iter().map(StandardRow))
            }
        }
        w.object(&[
            ("bundle_digest", &rava_stdlib::BUNDLE_DIGEST),
            ("modules", &Modules(self.0)),
            ("private_bridge", &rava_stdlib::BRIDGE_DIGEST),
            ("unicode_profile", &rava_stdlib::UNICODE_VERSION),
        ])
    }
}
struct Evidence<'a> {
    inputs: &'a [Input<'a>],
    objects: &'a [EvidenceObjects],
    compiler: &'a str,
}
impl Record for Evidence<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Row<'a> {
            input: &'a Input<'a>,
            object: &'a EvidenceObjects,
            compiler: &'a str,
        }
        impl Record for Row<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[
                    ("all_sources_digest", &self.object.source_digest.as_str()),
                    ("checked_contexts", &ContextDigests(&self.object.contexts)),
                    (
                        "common_interface_digest",
                        &self.object.interface_digest.as_str(),
                    ),
                    ("compiler_digest", &self.compiler),
                    (
                        "configuration_family_digest",
                        &self.object.family_digest.as_str(),
                    ),
                    (
                        "instance",
                        &self.input.normalized.instance_digest().as_str(),
                    ),
                ])
            }
        }
        struct ContextDigests<'a>(&'a [CheckedContext]);
        impl Record for ContextDigests<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.array(self.0.iter().map(|context| context.digest.as_str()))
            }
        }
        w.array(
            self.inputs
                .iter()
                .zip(self.objects)
                .map(|(input, object)| Row {
                    input,
                    object,
                    compiler: self.compiler,
                }),
        )
    }
}
pub(super) struct LockRecord<'a> {
    pub envelope: &'a CheckedLocalEnvelope<'a>,
    pub inputs: &'a [Input<'a>],
    pub selected: &'a [Selected<'a>],
    pub standard: &'a [Standard<'a>],
    pub evidence: &'a [EvidenceObjects],
    pub native: &'a LockedNative,
}
struct NativeRow<'a>(&'a NativeSelection);
impl Record for NativeRow<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.object(&[
            ("admission", &self.0.admission.as_str()),
            ("closure", &self.0.closure.as_str()),
            ("descriptor", &self.0.descriptor.as_str()),
            ("executable_plan", &self.0.executable_plan.as_str()),
            ("owner", &Module(&self.0.owner)),
            ("prerequisites", &self.0.prerequisites.as_str()),
            ("recipe", &self.0.recipe.as_str()),
        ])
    }
}
struct ObservationRow<'a>(&'a NativeObservation);
impl Record for ObservationRow<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        let next_review = self.0.next_review.to_string();
        let observed_at = self.0.observed_at.to_string();
        w.object(&[
            ("authority", &self.0.authority.as_str()),
            ("kind", &"native"),
            ("next_review", &next_review.as_str()),
            ("observed_at", &observed_at.as_str()),
            ("record_digest", &self.0.record_digest.as_str()),
        ])
    }
}
struct NativeRows<'a>(&'a [NativeSelection]);
impl Record for NativeRows<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.array(self.0.iter().map(NativeRow))
    }
}
struct ObservationRows<'a>(&'a [NativeObservation]);
impl Record for ObservationRows<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        w.array(self.0.iter().map(ObservationRow))
    }
}
impl Record for LockRecord<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Inputs<'a>(&'a [Input<'a>]);
        impl Record for Inputs<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.array(self.0.iter().map(InputIndex))
            }
        }
        struct Selection<'a>(&'a [Selected<'a>]);
        impl Record for Selection<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.array(self.0.iter().map(SelectedRow))
            }
        }
        let config = self.envelope.configuration();
        let configuration = config.canonical_bytes();
        let graph = self.envelope.graph_bytes();
        w.object(&[
            (
                "configuration",
                &Raw(&configuration[..configuration.len() - 1]),
            ),
            ("configuration_digest", &config.digest().as_str()),
            ("graph", &Raw(&graph[..graph.len() - 1])),
            (
                "interface_evidence",
                &Evidence {
                    inputs: self.inputs,
                    objects: self.evidence,
                    compiler: config.record().toolchain.compiler.as_str(),
                },
            ),
            ("native", &NativeRows(&self.native.selections)),
            ("observations", &ObservationRows(&self.native.observations)),
            ("schema", &"rava.lock"),
            ("selected_modules", &Selection(self.selected)),
            ("sources", &Inputs(self.inputs)),
            ("standard", &StandardInputs(self.standard)),
            ("version", &3u64),
        ])
    }
}
