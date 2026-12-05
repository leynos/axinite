// The shared Verus-annotated capability and row-selection kernel.
//
// Rust compiles this file through `include!` in
// `crates/monty-capabilities/src/lib.rs`, where the pinned `verus` macro
// erases the ghost code. Verus verifies the same text through
// `verus/monty_capabilities.rs`. Crate-level documentation lives in `lib.rs`;
// this file carries plain comments only, because the drift bridge rejects
// inner attributes in the shared source.

verus! {


/// Specification for the selected capability view.
pub open spec fn project_spec(available: u64, requested: u64, validated: u64) -> u64 {
    available & requested & validated
}

/// Specification for admission of one table index.
pub open spec fn admits_spec(view: u64, index: u64) -> bool {
    index < 64 && (view >> index) & 1 == 1
}

/// Specification for "every bit of the view is allowed".
pub open spec fn subset_spec(view: u64, allowed: u64) -> bool {
    view & !allowed == 0
}

/// The shipped projection body, proved equal to `project_spec`.
pub fn project(available: u64, requested: u64, validated: u64) -> (result: u64)
    ensures
        result == project_spec(available, requested, validated),
{
    available & requested & validated
}

/// The shipped admission body, proved equal to `admits_spec`.
pub fn admits(view: u64, index: u64) -> (result: bool)
    ensures
        result == admits_spec(view, index),
{
    index < 64 && (view >> index) & 1 == 1
}

/// The shipped subset body, proved equal to `subset_spec`.
pub fn is_subset(view: u64, allowed: u64) -> (result: bool)
    ensures
        result == subset_spec(view, allowed),
{
    view & !allowed == 0
}

/// The projection is exactly the intersection of its three inputs.
proof fn project_is_exact(available: u64, requested: u64, validated: u64)
    ensures
        project_spec(available, requested, validated)
            == (available & requested & validated),
{
    assert(project_spec(available, requested, validated)
        == (available & requested & validated)) by (bit_vector);
}

/// No selected bit comes from outside availability.
proof fn project_subset_available(available: u64, requested: u64, validated: u64)
    ensures
        subset_spec(project_spec(available, requested, validated), available),
{
    assert(subset_spec(project_spec(available, requested, validated), available))
        by (bit_vector);
}

/// No selected bit comes from outside the caller's request.
proof fn project_subset_requested(available: u64, requested: u64, validated: u64)
    ensures
        subset_spec(project_spec(available, requested, validated), requested),
{
    assert(subset_spec(project_spec(available, requested, validated), requested))
        by (bit_vector);
}

/// No selected bit comes from outside the validated set.
proof fn project_subset_validated(available: u64, requested: u64, validated: u64)
    ensures
        subset_spec(project_spec(available, requested, validated), validated),
{
    assert(subset_spec(project_spec(available, requested, validated), validated))
        by (bit_vector);
}

/// Narrowing availability cannot add a selected bit.
proof fn project_monotone_in_available(
    narrower: u64,
    wider: u64,
    requested: u64,
    validated: u64,
)
    requires
        // Stated bitwise so the `bit_vector` tactic can consume it; the
        // transparent [`subset_spec`] is definitionally the same condition.
        narrower & !wider == 0,
    ensures
        subset_spec(
            project_spec(narrower, requested, validated),
            project_spec(wider, requested, validated),
        ),
{
    // The projection intersects with `requested` and `validated`, so the
    // narrowed view cannot carry a bit the wider view lacks. The hypothesis is
    // repeated inside the assertion so the tactic has it as a bit-vector fact.
    assert((narrower & !wider == 0) ==> (((narrower & requested & validated) & !(wider & requested & validated)) == 0)) by (bit_vector);
}

/// Narrowing the request cannot add a selected bit.
proof fn project_monotone_in_requested(
    available: u64,
    narrower: u64,
    wider: u64,
    validated: u64,
)
    requires
        // Stated bitwise so the `bit_vector` tactic can consume it; the
        // transparent [`subset_spec`] is definitionally the same condition.
        narrower & !wider == 0,
    ensures
        subset_spec(
            project_spec(available, narrower, validated),
            project_spec(available, wider, validated),
        ),
{
    assert((narrower & !wider == 0) ==> (((available & narrower & validated) & !(available & wider & validated)) == 0)) by (bit_vector);
}

/// An index below the table size is admitted exactly when all three inputs
/// admit it.
proof fn admits_projection(
    available: u64,
    requested: u64,
    validated: u64,
    index: u64,
)
    requires
        index < 64,
    ensures
        admits_spec(project_spec(available, requested, validated), index)
            == (admits_spec(available, index)
                && admits_spec(requested, index)
                && admits_spec(validated, index)),
{
    assert(admits_spec(project_spec(available, requested, validated), index)
        == (admits_spec(available, index)
            && admits_spec(requested, index)
            && admits_spec(validated, index))) by (bit_vector);
}

/// An index outside the table is never admitted.
proof fn admits_outside_table(view: u64, index: u64)
    requires
        index >= 64,
    ensures
        !admits_spec(view, index),
{
}


broadcast use vstd::seq::group_seq_axioms;

/// Eligibility is the intersection of the three independent row facts.
pub open spec fn eligible(row: (bool, bool, bool)) -> bool {
    row.0 && row.1 && row.2
}
/// A named index operation supplies a stable quantifier trigger.
pub open spec fn selected_at(s: Seq<usize>, k: int) -> usize { s[k] }
/// Selects each eligible occurrence in the first `i` rows, in input order.
pub open spec fn selected_prefix(rows: Seq<(bool, bool, bool)>, i: int) -> Seq<usize>
    decreases i,
{
    if i <= 0 { Seq::empty() } else {
        let prev = selected_prefix(rows, i - 1);
        if eligible(rows[i - 1]) { prev.push((i - 1) as usize) } else { prev }
    }
}
/// The only possible addition on extending a prefix is its final index.
proof fn prefix_step(rows: Seq<(bool, bool, bool)>, i: int)
    requires 0 <= i < rows.len(),
    ensures selected_prefix(rows, i + 1) == if eligible(rows[i]) {
        selected_prefix(rows, i).push(i as usize)
    } else { selected_prefix(rows, i) },
{}
/// Every output occurrence names an eligible row inside the prefix.
proof fn prefix_sound(rows: Seq<(bool, bool, bool)>, i: int, k: int)
    requires 0 <= i <= rows.len(), i <= usize::MAX,
        0 <= k < selected_prefix(rows, i).len(),
    ensures selected_at(selected_prefix(rows, i), k) < i,
        eligible(rows[selected_at(selected_prefix(rows, i), k) as int]),
    decreases i,
{
    let prev = selected_prefix(rows, i - 1);
    if eligible(rows[i - 1]) {
        if k < prev.len() {
            prefix_sound(rows, i - 1, k);
        } else {
            assert(k == prev.len());
            assert(selected_at(selected_prefix(rows, i), k) == (i - 1) as usize);
        }
    } else {
        prefix_sound(rows, i - 1, k);
    }
}
/// Every eligible row has an output occurrence (including the appended row).
proof fn prefix_complete(rows: Seq<(bool, bool, bool)>, i: int, j: int)
    requires 0 <= i <= rows.len(), i <= usize::MAX,
        0 <= j < i, eligible(rows[j]),
    ensures selected_prefix(rows, i).contains(j as usize),
    decreases i,
{
    if j < i - 1 {
        prefix_complete(rows, i - 1, j);
        let prev = selected_prefix(rows, i - 1);
        let k = choose|k: int| 0 <= k < prev.len() && prev[k] == j as usize;
        assert(selected_prefix(rows, i)[k] == j as usize);
    } else {
        assert(j == i - 1);
        assert(selected_prefix(rows, i)[selected_prefix(rows, i - 1).len() as int] == j as usize);
    }
}
/// Old pairs retain their order; a new last index is above all old indices.
proof fn prefix_ascending(rows: Seq<(bool, bool, bool)>, i: int, k: int, l: int)
    requires 0 <= i <= rows.len(), i <= usize::MAX,
        0 <= k < l < selected_prefix(rows, i).len(),
    ensures selected_at(selected_prefix(rows, i), k) < selected_at(selected_prefix(rows, i), l),
    decreases i,
{
    let prev = selected_prefix(rows, i - 1);
    if eligible(rows[i - 1]) && l == prev.len() {
        prefix_sound(rows, i - 1, k);
    } else {
        prefix_ascending(rows, i - 1, k, l);
    }
}

/// No eligible rows means no selected occurrence can exist.
proof fn empty_denies_all(rows: Seq<(bool, bool, bool)>)
    requires
        rows.len() <= usize::MAX,
        forall|j: int| 0 <= j < rows.len() ==> !#[trigger] eligible(rows[j]),
    ensures selected_prefix(rows, rows.len() as int).len() == 0,
{
    if selected_prefix(rows, rows.len() as int).len() > 0 {
        prefix_sound(rows, rows.len() as int, 0);
        let j = selected_at(selected_prefix(rows, rows.len() as int), 0) as int;
        assert(!eligible(rows[j]));
    }
}

/// Checks the executable row facts against the eligibility specification.
fn row_is_eligible(row: (bool, bool, bool)) -> (selected: bool)
    ensures selected == eligible(row),
{
    row.0 && row.1 && row.2
}

/// Returns precisely the eligible source indices, in increasing order.
///
/// Each row records availability, request membership, and validation. The
/// kernel accepts arbitrary slice lengths; the parent separately limits its
/// name-sorted table to 64 entries. Repeated row values remain distinct
/// occurrences. The returned indices refer to the original immutable table.
pub fn select_indices(rows: &[(bool, bool, bool)]) -> (out: Vec<usize>)
    ensures
        out@ == selected_prefix(rows@, rows.len() as int),
        out.len() <= rows.len(),
        forall|k: int| #![trigger selected_at(out@, k)] 0 <= k < out.len() ==> selected_at(out@, k) < rows.len()
            && eligible(rows@[selected_at(out@, k) as int]),
        forall|j: int| #![trigger eligible(rows@[j])] 0 <= j < rows.len() && eligible(rows@[j])
            ==> out@.contains(j as usize),
        forall|k: int, l: int| #![trigger selected_at(out@, k), selected_at(out@, l)] 0 <= k < l < out.len()
            ==> selected_at(out@, k) < selected_at(out@, l),
{
    let mut out = Vec::new();
    let mut i: usize = 0;
    while i < rows.len()
        invariant
            i <= rows.len(),
            out@ == selected_prefix(rows@, i as int),
            out.len() <= i,
        decreases rows.len() - i,
    {
        let ghost before = out@;
        proof { prefix_step(rows@, i as int); }
        let row = rows[i];
        if row_is_eligible(row) {
            out.push(i);
            proof { assert(out@ == before.push(i)); }
        }
        i += 1;
    }
    proof {
        assert forall|k: int| #![trigger selected_at(out@, k)] 0 <= k < out.len() implies selected_at(out@, k) < rows.len()
            && eligible(rows@[selected_at(out@, k) as int]) by {
            prefix_sound(rows@, rows.len() as int, k);
        }
        assert forall|j: int| #![trigger eligible(rows@[j])] 0 <= j < rows.len() && eligible(rows@[j])
            implies out@.contains(j as usize) by {
            prefix_complete(rows@, rows.len() as int, j);
        }
        assert forall|k: int, l: int| #![trigger selected_at(out@, k), selected_at(out@, l)] 0 <= k < l < out.len()
            implies selected_at(out@, k) < selected_at(out@, l) by {
            prefix_ascending(rows@, rows.len() as int, k, l);
        }
    }
    out
}

}
