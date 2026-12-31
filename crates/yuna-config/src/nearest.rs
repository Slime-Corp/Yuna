//! The known word nearest to one that is not, for an error's fix.

/// The longest word compared: a name is shorter, and the comparison's time grows with the square of it.
const LONGEST: usize = 48;

/// The one of `known` that `word` was probably meant to be, letter case and `_` for `-` aside: at most a
/// third of its letters differ. The first when two are as near.
pub(crate) fn nearest<'k>(word: &str, known: impl Iterator<Item = &'k str>) -> Option<&'k str> {
    let word = plain(word)?;
    known
        .filter_map(|candidate| Some((distance(&word, &plain(candidate)?), candidate)))
        .filter(|(distance, candidate)| *distance <= (candidate.chars().count() / 3).max(1))
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

/// `word`'s characters as they are compared; none when it is empty or too long.
fn plain(word: &str) -> Option<Vec<char>> {
    let plain: Vec<char> = word
        .chars()
        .take(LONGEST + 1)
        .map(|character| match character {
            '_' => '-',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    (1..=LONGEST).contains(&plain.len()).then_some(plain)
}

/// How many characters to add, take out, change or swap with the next to make `from` into `to`.
fn distance(from: &[char], to: &[char]) -> usize {
    // The rows of the usual table: `rows[i][j]` for the first `i` of `from` and `j` of `to`.
    let mut rows = vec![vec![0; to.len() + 1]; from.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=from.len() {
        for j in 1..=to.len() {
            let changed = usize::from(from[i - 1] != to[j - 1]);
            let mut least = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + changed);
            if i > 1 && j > 1 && from[i - 1] == to[j - 2] && from[i - 2] == to[j - 1] {
                least = least.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = least;
        }
    }
    rows[from.len()][to.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_misspelt_finds_the_one_meant_and_another_finds_none() {
        let known = ["gaps", "tiling", "default-column-width", "close-window"];
        let near = |word| nearest(word, known.into_iter());
        assert_eq!(near("gasp"), Some("gaps"));
        assert_eq!(near("Tiling"), Some("tiling"));
        assert_eq!(near("close_window"), Some("close-window"));
        assert_eq!(near("default-colum-width"), Some("default-column-width"));
        assert_eq!(near("shadow"), None);
        assert_eq!(near(""), None);
        assert_eq!(near(&"g".repeat(1_000_000)), None);
    }
}
