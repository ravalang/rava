use super::*;
use RecipeDefinition::{Argument, Named, Root};

pub(in crate::elaboration::types) const SHAPES: &[FixedShape] = &[
    FixedShape {
        name: "Pair",
        arity: 2,
        kind: ShapeKind::Record,
        private: false,
        members: &[
            FixedMember {
                name: "left",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "right",
                payload: Some(Argument(1)),
            },
        ],
    },
    FixedShape {
        name: "Index",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "value",
            payload: Some(Named("Nat", &[])),
        }],
    },
    FixedShape {
        name: "Position",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "value",
            payload: Some(Named("Nat", &[])),
        }],
    },
    FixedShape {
        name: "Option",
        arity: 1,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "present",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "absent",
                payload: None,
            },
        ],
    },
    FixedShape {
        name: "Outcome",
        arity: 2,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "perfect",
                payload: Some(Argument(0)),
            },
            FixedMember {
                name: "imperfect",
                payload: Some(Argument(1)),
            },
        ],
    },
    FixedShape {
        name: "List",
        arity: 1,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "empty",
                payload: None,
            },
            FixedMember {
                name: "cons",
                payload: Some(Named("Pair", &[Argument(0), Root])),
            },
        ],
    },
    FixedShape {
        name: "ArithmeticIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[FixedMember {
            name: "DivisionByZero",
            payload: None,
        }],
    },
    FixedShape {
        name: "AssessmentIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[FixedMember {
            name: "DifferentSubjects",
            payload: None,
        }],
    },
    FixedShape {
        name: "RangeIssue",
        arity: 0,
        kind: ShapeKind::Variant,
        private: false,
        members: &[
            FixedMember {
                name: "Negative",
                payload: None,
            },
            FixedMember {
                name: "ZeroPosition",
                payload: None,
            },
            FixedMember {
                name: "OutOfRange",
                payload: None,
            },
        ],
    },
];

pub(in crate::elaboration::types) fn ordinary(name: &str) -> Option<&'static FixedShape> {
    SHAPES.iter().find(|shape| shape.name == name)
}
