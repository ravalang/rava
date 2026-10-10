use super::*;
use crate::package::external::{
    Instance, InstanceDependency, ModuleId, ModuleOwner, SemanticContext,
};

pub(super) struct Raw<'a>(pub &'a [u8]);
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
struct Context<'a>(&'a SemanticContext);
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
struct Dependencies<'a>(&'a [InstanceDependency]);
impl Record for Dependencies<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Edge<'a>(&'a InstanceDependency);
        impl Record for Edge<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[
                    ("alias", &self.0.alias.as_str()),
                    ("instance", &self.0.instance.as_str()),
                ])
            }
        }
        w.array(self.0.iter().map(Edge))
    }
}
struct Instances<'a>(&'a [(Digest, Instance)]);
impl Record for Instances<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Entry<'a>(&'a (Digest, Instance));
        impl Record for Entry<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                let Instance::Local {
                    local_content_digest,
                    semantic_context,
                    dependencies,
                } = &self.0.1
                else {
                    return Err(Error::Key);
                };
                w.object(&[
                    ("dependencies", &Dependencies(dependencies)),
                    ("digest", &self.0.0.as_str()),
                    ("kind", &"local"),
                    ("local_content_digest", &local_content_digest.as_str()),
                    ("semantic_context", &Context(semantic_context)),
                ])
            }
        }
        w.array(self.0.iter().map(Entry))
    }
}
struct Modules<'a>(&'a [ModuleId]);
impl Record for Modules<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct Owner<'a>(&'a ModuleOwner);
        impl Record for Owner<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                let ModuleOwner::Local { instance } = self.0 else {
                    return Err(Error::Key);
                };
                w.object(&[("instance", &instance.as_str()), ("kind", &"local")])
            }
        }
        struct Module<'a>(&'a ModuleId);
        impl Record for Module<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[("domain", &self.0.domain), ("owner", &Owner(&self.0.owner))])
            }
        }
        w.array(self.0.iter().map(Module))
    }
}
pub(super) struct Graph<'a> {
    pub graph: &'a CheckedSourceGraph,
    pub configuration: &'a CheckedConfiguration,
    pub request: &'a str,
    pub flat: bool,
}
impl Record for Graph<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        let instances = Instances(self.graph.instances().instances());
        let modules = Modules(self.graph.instances().modules());
        let configuration = self.configuration.digest().as_str();
        let root = self.graph.instances().root().as_str();
        let standard = self.graph.standard_requirements();
        if self.flat {
            w.object(&[
                ("instances", &instances),
                ("modules", &modules),
                ("publications", &Empty),
                ("request_digest", &self.request),
                ("root", &root),
                ("schema", &"rava.resolved-graph"),
                ("selected_build_configuration_digest", &configuration),
                ("source_observations", &Empty),
                ("standard_requirements", &standard),
                ("version", &1u64),
            ])
        } else {
            w.object(&[
                ("instances", &instances),
                ("modules", &modules),
                ("publications", &Empty),
                ("request_digest", &self.request),
                ("root", &root),
                ("selected_build_configuration_digest", &configuration),
                ("source_observations", &Empty),
                ("standard_requirements", &standard),
            ])
        }
    }
}
pub(super) struct Request<'a> {
    pub graph: &'a CheckedSourceGraph,
    pub configuration: &'a CheckedConfiguration,
    pub previous: Option<&'a [u8]>,
    pub root_manifest: &'a str,
    pub offsets: &'a [usize],
}
impl Record for Request<'_> {
    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
        struct RequestContext<'a>(&'a CheckedConfiguration);
        impl Record for RequestContext<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[
                    (
                        "expected_standard_bundle_digest",
                        &self.0.record().expected_standard_bundle_digest.as_str(),
                    ),
                    ("language_profile", &self.0.record().language_profile),
                ])
            }
        }
        struct Selection(bool);
        impl Record for Selection {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                w.object(&[("kind", &if self.0 { "retain" } else { "fresh" })])
            }
        }
        struct Edges<'a>(&'a [super::super::CapturedLocalEdge]);
        impl Record for Edges<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                struct Edge<'a>(&'a super::super::CapturedLocalEdge);
                impl Record for Edge<'_> {
                    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                        w.object(&[
                            ("alias", &self.0.alias().as_str()),
                            ("node", &(self.0.to().number() as u64)),
                        ])
                    }
                }
                w.array(self.0.iter().map(Edge))
            }
        }
        struct Nodes<'a>(&'a Request<'a>);
        impl Record for Nodes<'_> {
            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                struct Node<'a> {
                    node: &'a super::super::CapturedLocalNode,
                    edges: Edges<'a>,
                }
                impl Record for Node<'_> {
                    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                        let native = self.node.native();
                        // Native inputs are identities, not stored sources; a
                        // node without them keeps its original record.
                        if native.is_empty() {
                            return w.object(&[
                                ("files", &Files(self.node.files())),
                                ("input_digest", &self.node.input_digest().as_str()),
                                ("local_edges", &self.edges),
                                ("manifest", &self.node.manifest_source().text()),
                                ("node", &(self.node.id().number() as u64)),
                            ]);
                        }
                        w.object(&[
                            ("files", &Files(self.node.files())),
                            ("input_digest", &self.node.input_digest().as_str()),
                            ("local_edges", &self.edges),
                            ("manifest", &self.node.manifest_source().text()),
                            ("native", &NativeFiles(native)),
                            ("node", &(self.node.id().number() as u64)),
                        ])
                    }
                }
                /// Native input identities; a declaration's bytes are a
                /// retained object, as module sources are.
                struct NativeFiles<'a>(&'a [super::super::inputs::CapturedNativeFile]);
                impl Record for NativeFiles<'_> {
                    fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                        struct Row<'a>(&'a super::super::inputs::CapturedNativeFile);
                        impl Record for Row<'_> {
                            fn write(&self, w: &mut Writer<'_>) -> Result<(), Error> {
                                w.object(&[
                                    ("declaration", &self.0.source().is_some()),
                                    ("digest", &self.0.digest().as_str()),
                                    ("length", &self.0.length()),
                                    ("path", &self.0.path().as_str()),
                                ])
                            }
                        }
                        w.array(self.0.iter().map(Row))
                    }
                }
                let discovery = self.0.graph.discovery();
                w.array(discovery.nodes().iter().enumerate().map(|(i, node)| Node {
                    node,
                    edges: Edges(&discovery.edges()[self.0.offsets[i]..self.0.offsets[i + 1]]),
                }))
            }
        }
        w.object(&[
            ("compatibility", &Empty),
            ("context", &RequestContext(self.configuration)),
            ("local_snapshots", &Nodes(self)),
            ("previous", &self.previous.map(Raw)),
            ("root_manifest_digest", &self.root_manifest),
            (
                "selected_build_configuration_digest",
                &self.configuration.digest().as_str(),
            ),
            ("selection", &Selection(self.previous.is_some())),
            ("sources", &Empty),
        ])
    }
}
