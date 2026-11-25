/// A rule a project's data breaks. The interface says it in the user's language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainError {
    /// The name is empty once trimmed.
    EmptyName,
    /// The name is longer than `max` characters.
    NameTooLong { max: usize },
    /// A date that is not a real `YYYY-MM-DD` day.
    BadDate,
    /// A term outside 1 to `max` calendar days.
    TermDays { max: u32 },
    /// The end date comes before the start date.
    DateOrder,
}

impl From<DomainError> for crate::DbError {
    fn from(error: DomainError) -> Self {
        crate::Rule::Project(error).into()
    }
}
