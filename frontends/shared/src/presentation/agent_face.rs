//! The monogram for an agent without a profile picture.

pub const HUES: [&str; 7] = [
    "#6aa5ff", "#5fd0a4", "#e0a458", "#b994f7", "#d98ad6", "#58c4dc", "#c7c76a",
];

/// Picks a stable hue from the name using signed 32-bit wrapping.
pub fn hue_index(name: &str) -> usize {
    let hash = name.chars().fold(7_i32, |hash, letter| {
        // The mock spreads the string into code points, then uses charCodeAt(0).
        let unit = letter.encode_utf16(&mut [0; 2])[0];
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    });
    hash.rem_euclid(HUES.len() as i32) as usize
}

/// The first uppercase character of the trimmed name, or '?' for a blank name.
pub fn initial(name: &str) -> char {
    name.trim()
        .chars()
        .next()
        .and_then(|letter| letter.to_uppercase().next())
        .unwrap_or('?')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rust_port_matches_the_shared_face_vectors() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("agent_face/vectors.json")).unwrap();
        for vector in file["vectors"].as_array().unwrap() {
            let name = vector["name"].as_str().unwrap();
            assert_eq!(
                hue_index(name),
                vector["hueIndex"].as_u64().unwrap() as usize,
                "{name}"
            );
            assert_eq!(
                initial(name).to_string(),
                vector["initial"].as_str().unwrap(),
                "{name}"
            );
        }
    }
}
