//! Which files are migrations, in which order they run, and which are still to be applied.
//! Shared with the build script, which embeds the files in this order.

/// A migration is `sql/[0-8]*.sql`. `99_smoke.sql` is a test, never a migration.
pub fn is_migration(name: &str) -> bool {
    name.ends_with(".sql")
        && name
            .chars()
            .next()
            .is_some_and(|c| ('0'..='8').contains(&c))
}

/// The migrations among `names`, in the order they are applied: by name.
pub fn ordered<S: AsRef<str>>(names: &[S]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .map(|n| n.as_ref().to_string())
        .filter(|n| is_migration(n))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The files still to apply: those of `files` (in their order) that `done` does not name.
/// A recorded name that is no file any more is ignored.
pub fn pending<'a, S: AsRef<str>>(files: &[&'a str], done: &[S]) -> Vec<&'a str> {
    files
        .iter()
        .copied()
        .filter(|f| !done.iter().any(|d| d.as_ref() == *f))
        .collect()
}

#[cfg(test)]
#[path = "migrate_plan_tests.rs"]
mod tests;
