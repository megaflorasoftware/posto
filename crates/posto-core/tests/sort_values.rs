//! Port of `packages/core/test/sort-values.test.ts`.

use posto_core::posto::config::{compare_sort_values, sort_comparison_mode, SortComparisonMode};
use posto_core::SortDirection;

fn sorted(values: &[&str]) -> Vec<String> {
    let mode = sort_comparison_mode(values);
    let mut sorted: Vec<String> = values.iter().map(|value| value.to_string()).collect();
    sorted.sort_by(|a, b| compare_sort_values(a, b, SortDirection::Asc, Some(mode)));
    sorted
}

#[test]
fn sorts_homogeneous_numbers_numerically() {
    assert_eq!(sorted(&["10", "2", "1.5"]), ["1.5", "2", "10"]);
}

#[test]
fn ignores_empty_values_when_selecting_numeric_mode() {
    assert_eq!(
        sort_comparison_mode(&["10", "", "2"]),
        SortComparisonMode::Numeric
    );
    assert_eq!(sorted(&["10", "", "2"]), ["", "2", "10"]);
    assert_eq!(sorted(&["-1", "", "-10"]), ["", "-10", "-1"]);
}

#[test]
fn sorts_a_mixed_column_lexically_for_every_pair() {
    assert_eq!(sorted(&["2", "word", "10"]), ["2", "10", "word"]);
    assert_eq!(sorted(&["word", "10", "2"]), ["2", "10", "word"]);
}

#[test]
fn keeps_natural_collation_for_labels() {
    assert_eq!(
        sorted(&["Chapter 10", "Chapter 2"]),
        ["Chapter 2", "Chapter 10"]
    );
}
