//! The owner password's rules and the words for its refusals. The graphical
//! settings page and the phone bridge both use these, so they say the same thing.

use std::ops::RangeInclusive;

/// The length a new owner password must have, in bytes.
pub const NEW_PASSWORD_LENGTH: RangeInclusive<usize> = 10..=1024;

/// Shown when the owner's password status cannot be read.
pub const UNREADABLE: &str = "Couldn't check the password. Open this page again to retry.";

/// Why a new password is refused before anything is sent.
pub fn check_new_password(next: &str, repeat: &str) -> Result<(), &'static str> {
    if next != repeat {
        return Err("The new passwords don't match.");
    }
    if !NEW_PASSWORD_LENGTH.contains(&next.len()) {
        return Err("Use 10 to 1024 characters.");
    }
    Ok(())
}

/// Why the daemon did not save the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFailure {
    /// The current password is wrong, or the session has ended.
    WrongCurrent,
    /// Guessing is limited for a while.
    TooManyAttempts,
    /// Only the owner can set the password here.
    NotOwner,
    Other,
}

pub fn save_failure_message(failure: SaveFailure) -> &'static str {
    match failure {
        SaveFailure::WrongCurrent => "The current password is incorrect, or the session has ended.",
        SaveFailure::TooManyAttempts => "Too many attempts. Try again later.",
        SaveFailure::NotOwner => "Only the owner can set a password here.",
        SaveFailure::Other => "Couldn't save the password.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_password_repeats_and_has_ten_to_1024_bytes() {
        assert_eq!(
            check_new_password("abcdefghij", "abcdefghix"),
            Err("The new passwords don't match.")
        );
        assert_eq!(
            check_new_password("short", "short"),
            Err("Use 10 to 1024 characters.")
        );
        let long = "a".repeat(1025);
        assert_eq!(
            check_new_password(&long, &long),
            Err("Use 10 to 1024 characters.")
        );
        let ten = "a".repeat(10);
        assert_eq!(check_new_password(&ten, &ten), Ok(()));
        let max = "a".repeat(1024);
        assert_eq!(check_new_password(&max, &max), Ok(()));
    }
}
