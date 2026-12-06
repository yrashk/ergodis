# Weighted selection under one capacity

Use `capacity-select` when each family has a finite list of options and every
option uses the same kind of capacity. The solver selects up to one option
per family. Each option has an integer load and an additive score vector.
Earlier score positions have higher priority, so a gain at the first differing
position decides which result is better.

For example, use the score vector `[1, quantity]` to maximize completed orders
first and then shipped units. Use `[value]` for ordinary weighted knapsack.

```sh
ergodis capacity-select --input - <<'JSON'
{
  "capacity": 10,
  "priorities": 2,
  "families": [
    [{"weight": 4, "score": [1, 4]}],
    [{"weight": 4, "score": [1, 4]}],
    [{"weight": 6, "score": [1, 6]}]
  ]
}
JSON
```

The result has `status: "optimal"`, score `[2, 10]`, and
`used_capacity: 10`. Each entry in `choices` gives the original zero-based
`family` and `option` indices. Empty families, zero loads, and negative scores
are valid. Set a positive `priorities` count and supply exactly that many
signed 64-bit integers per option. Capacity and loads are unsigned 32-bit
integers. Equal scores prefer the least capacity used. At the same capacity
and score, the solver prefers skipping the current family, then the first
option in its input order.

The Rust entry point is `ergodis::capacity_selection::solve`. It keeps the best
score for each reachable load after each family. It skips families with no
option within capacity and divides the remaining loads by their greatest
common divisor. The table ends at the smaller of the requested capacity and
the maximum possible load, rounded down in those units. The reported load
still uses the input units. Runtime scales with the normalized capacity, the
number of feasible options, and the number of priorities. To reconstruct the
witness, each active family stores a packed choice per load. A family with
one option at index zero uses one bit per load, plus padding to a machine word.
When each active family can only take its first option and there are at most
two priorities, the solver checks whether it can encode all scores and the
used-load tie-break in one 64-bit rank. If so, it updates one row in place.
Larger scores and general option lists use the two-row solver.

The CLI defaults to 64 MiB of solver storage and 67,108,864 work units.
Override the limits with `--workspace-bytes` and `--work-units`. Work units
bound option visits and capacity scans over score components. The workspace limit
covers the DP tables, witness storage and result buffers. The CLI parses JSON
before applying those limits. A limit, allocation failure, or winning score
outside the signed 64-bit range returns an error. A successful result always
contains a complete optimum and its witness.
