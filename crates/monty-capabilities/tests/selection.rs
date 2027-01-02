//! Independent executable checks for the unbounded ordered-selection kernel.

use googletest::prelude::*;
use monty_capabilities::select_indices;
use pretty_assertions::assert_eq;
use proptest::prelude::*;
use rstest::rstest;

/// Set intersection expressed independently of the production loop.
fn oracle(rows: &[(bool, bool, bool)]) -> Vec<usize> {
    let available: std::collections::BTreeSet<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| row.0.then_some(i))
        .collect();
    let requested: std::collections::BTreeSet<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| row.1.then_some(i))
        .collect();
    let validated: std::collections::BTreeSet<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| row.2.then_some(i))
        .collect();
    available
        .intersection(&requested)
        .copied()
        .filter(|i| validated.contains(i))
        .collect()
}

#[rstest]
#[case(false, false, false, false)]
#[case(false, false, true, false)]
#[case(false, true, false, false)]
#[case(false, true, true, false)]
#[case(true, false, false, false)]
#[case(true, false, true, false)]
#[case(true, true, false, false)]
#[case(true, true, true, true)]
fn every_partition_is_exercised(
    #[case] available: bool,
    #[case] requested: bool,
    #[case] validated: bool,
    #[case] selected: bool,
) {
    let result = select_indices(&[(available, requested, validated)]);
    assert_that!(result.len(), eq(usize::from(selected)));
    assert_eq!(result, if selected { vec![0] } else { vec![] });
}

#[rstest]
#[case(0)]
#[case(1)]
#[case(64)]
#[case(65)]
#[case(257)]
fn repeated_rows_remain_distinct_occurrences(#[case] length: usize) {
    let rows = vec![(true, true, true); length];
    assert_eq!(select_indices(&rows), (0..length).collect::<Vec<_>>());
}

#[test]
fn independent_oracle_rejects_empty_and_missing_request_mutants() {
    let witness = [(true, true, true), (true, false, true)];
    let expected = oracle(&witness);
    assert_ne!(expected, Vec::<usize>::new());
    let missing_request: Vec<_> = witness
        .iter()
        .enumerate()
        .filter_map(|(i, row)| (row.0 && row.2).then_some(i))
        .collect();
    assert_ne!(expected, missing_request);
    assert_eq!(select_indices(&witness), expected);
}

proptest! {
    #[test]
    fn selection_matches_independent_intersection(
        rows in prop::collection::vec((any::<bool>(), any::<bool>(), any::<bool>()), 0..513),
    ) {
        let indices = select_indices(&rows);
        prop_assert_eq!(&indices, &oracle(&rows));
        prop_assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
