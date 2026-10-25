"""Expected results for the pure complete-program examples."""
PURE = {
    'tree-walk': 'Traversal { leaves: [2, 5, 7], count: 3, total: 14 }\n',
    'exact-finance': 'perfect(Invoice { subtotal: 68.97, tax: 5.17275, total: 74.14275, installment: RoundingReceipt { original: 24.71425, rounded: 24.71 } })\n',
    'tiny-parser': 'perfect(ParserReport { value: 64, malformed_rejected: true })\n',
    'collection-report': 'CollectionReport { grouped: [RegionalReport { region: "East", total: 3 }, RegionalReport { region: "West", total: 12 }], priorities: [("East", 2), ("West", 3)], regions: ["East", "West"] }\n',
    'team-validation': '[Review { accepted: true, administrators: [1, 2, 3], explanation: "Three distinct administrators verified" }, Review { accepted: false, administrators: [1, 2], explanation: "valid team: a valid team must have at least 3 administrators; it has 2 (distinct values)." }]\n',
}
