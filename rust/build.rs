use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let mut sequences: Vec<_> = emojis::iter()
        .flat_map(|emoji| std::iter::once(emoji).chain(emoji.skin_tones().into_iter().flatten()))
        .map(emojis::Emoji::as_str)
        .filter(|sequence| {
            sequence.len() <= 36
                && emojis::get(sequence).is_some_and(|emoji| emoji.as_str() == *sequence)
        })
        .collect();
    sequences.sort_unstable();
    sequences.dedup();

    let mut text = String::new();
    let mut offsets = Vec::with_capacity(sequences.len());
    for sequence in sequences {
        offsets.push(u16::try_from(text.len()).expect("emoji table exceeded u16 offsets"));
        text.push_str(sequence);
        text.push('\n');
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("missing Cargo output directory"));
    fs::write(
        output.join("reaction_emojis.rs"),
        format!(
            "const EMOJI_TEXT: &str = {text:?};\nconst EMOJI_OFFSETS: &[u16] = &{offsets:?};\n"
        ),
    )
    .expect("could not write emoji table");
}
