//! Syntax-only const byte-offset plans; copied from the reviewed independent parser.
//! No runtime recipe dispatch or materialization is imported.
use super::DEPTH_LIMIT as MAX_TYPE_DEPTH;
use rava_core::resources::Shape;

const BYTE_LIMIT: usize = 16_384;
const ABSENT: usize = usize::MAX;

#[derive(Clone, Copy)]
pub(super) struct Range {
    pub(super) start: usize,
    pub(super) count: usize,
}
impl Range {
    const EMPTY: Self = Self { start: 0, count: 0 };
}

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) nodes: Range,
    pub(super) bytes: usize,
}
impl Field {
    const EMPTY: Self = Self {
        nodes: Range::EMPTY,
        bytes: 0,
    };
}

#[derive(Clone, Copy)]
pub(super) struct Node {
    pub(super) start: usize,
    pub(super) name_end: usize,
    pub(super) end: usize,
    // Edges are local to this field's node slice, never to the whole catalog.
    pub(super) first_child: Option<usize>,
    pub(super) next_sibling: Option<usize>,
    pub(super) max_relative_depth: usize,
}
impl Node {
    const EMPTY: Self = Self {
        start: 0,
        name_end: ABSENT,
        end: ABSENT,
        first_child: None,
        next_sibling: None,
        max_relative_depth: 0,
    };
}

pub(super) const fn capacities(shapes: &[Shape]) -> (usize, usize) {
    let mut fields = 0;
    let mut nodes = 0;
    let mut ordinal = 0;
    while ordinal < shapes.len() {
        let mut member = 0;
        while member < shapes[ordinal].fields.len() {
            fields += 1;
            let text = shapes[ordinal].fields[member].1.as_bytes();
            // Every valid nonempty pattern has one root; each '<' or ','
            // introduces precisely one further node. Malformed input may
            // overestimate this capacity but can never publish a plan.
            if !text.is_empty() {
                nodes += 1;
            }
            let mut byte = 0;
            while byte < text.len() {
                if text[byte] == b'<' || text[byte] == b',' {
                    nodes += 1;
                }
                byte += 1;
            }
            member += 1;
        }
        ordinal += 1;
    }
    (fields, nodes)
}

pub(super) struct Plan<const RESOURCES: usize, const FIELDS: usize, const NODES: usize> {
    pub(super) resources: [Range; RESOURCES],
    pub(super) fields: [Field; FIELDS],
    pub(super) nodes: [Node; NODES],
    node_count: usize,
}
impl<const RESOURCES: usize, const FIELDS: usize, const NODES: usize>
    Plan<RESOURCES, FIELDS, NODES>
{
    pub(super) const fn derive(shapes: &[Shape]) -> Self {
        let mut plan = Self {
            resources: [Range::EMPTY; RESOURCES],
            fields: [Field::EMPTY; FIELDS],
            nodes: [Node::EMPTY; NODES],
            node_count: 0,
        };
        let mut ordinal = 0;
        let mut field = 0;
        while ordinal < shapes.len() && ordinal < RESOURCES {
            let first_field = field;
            let mut member = 0;
            while member < shapes[ordinal].fields.len() && field < FIELDS {
                let text = shapes[ordinal].fields[member].1;
                let first_node = plan.node_count;
                let valid = plan.parse_field(text);
                if !valid {
                    // No partial plan, including its otherwise valid prefix,
                    // is reachable after a syntax, limit or capacity failure.
                    plan.node_count = first_node;
                }
                plan.fields[field] = Field {
                    nodes: Range {
                        start: first_node,
                        count: plan.node_count - first_node,
                    },
                    bytes: text.len(),
                };
                member += 1;
                field += 1;
            }
            plan.resources[ordinal] = Range {
                start: first_field,
                count: field - first_field,
            };
            ordinal += 1;
        }
        plan
    }

    const fn finish_child(&mut self, base: usize, child: usize, parent: usize, end: usize) {
        let child = base + child;
        if self.nodes[child].name_end == ABSENT {
            self.nodes[child].name_end = end;
            self.nodes[child].end = end;
        }
        let relative_depth = self.nodes[child].max_relative_depth + 1;
        let parent = base + parent;
        if relative_depth > self.nodes[parent].max_relative_depth {
            self.nodes[parent].max_relative_depth = relative_depth;
        }
    }

    // Independent const implementation of pattern::parse's ASCII grammar.
    // Runtime parsing remains the oracle and handles every unavailable field.
    const fn parse_field(&mut self, text: &str) -> bool {
        if text.is_empty() || text.len() > BYTE_LIMIT || MAX_TYPE_DEPTH == 0 {
            return false;
        }
        let base = self.node_count;
        let mut parents = [ABSENT; MAX_TYPE_DEPTH];
        let mut last_children = [ABSENT; MAX_TYPE_DEPTH];
        let mut depth = 0;
        let mut state = 0; // Name required, name in progress, completed list.
        let mut segment = false;
        let mut first_open = false;
        let mut current = ABSENT;
        let mut index = 0;
        while index < text.len() {
            let byte = text.as_bytes()[index];
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' => {
                    if state == 2 {
                        return false;
                    }
                    if state == 0 {
                        if self.node_count == NODES {
                            return false;
                        }
                        current = self.node_count - base;
                        self.nodes[self.node_count] = Node {
                            start: index,
                            ..Node::EMPTY
                        };
                        self.node_count += 1;
                        if depth > 0 {
                            let previous = last_children[depth - 1];
                            if previous == ABSENT {
                                self.nodes[base + parents[depth - 1]].first_child = Some(current);
                            } else {
                                self.nodes[base + previous].next_sibling = Some(current);
                            }
                            last_children[depth - 1] = current;
                        }
                    }
                    state = 1;
                    segment = true;
                }
                b'.' if state == 1 && segment => segment = false,
                b'<' if state == 1 && segment => {
                    if depth == 0 {
                        if first_open {
                            return false;
                        }
                        first_open = true;
                    }
                    if depth + 1 >= MAX_TYPE_DEPTH {
                        return false;
                    }
                    self.nodes[base + current].name_end = index;
                    parents[depth] = current;
                    last_children[depth] = ABSENT;
                    depth += 1;
                    state = 0;
                    segment = false;
                }
                b',' if depth > 0 && (state == 2 || state == 1 && segment) => {
                    self.finish_child(base, current, parents[depth - 1], index);
                    state = 0;
                    segment = false;
                }
                b'>' if depth > 0 && (state == 2 || state == 1 && segment) => {
                    let parent = parents[depth - 1];
                    self.finish_child(base, current, parent, index);
                    depth -= 1;
                    current = parent;
                    self.nodes[base + current].end = index + 1;
                    state = 2;
                    if depth == 0 && index + 1 != text.len() {
                        return false;
                    }
                }
                _ => return false,
            }
            index += 1;
        }
        if depth != 0 || !(state == 2 || state == 1 && segment) {
            return false;
        }
        if self.nodes[base].name_end == ABSENT {
            self.nodes[base].name_end = text.len();
            self.nodes[base].end = text.len();
        }
        true
    }
}
