//! Keyboard layout conversion (EN QWERTY <-> RU ЙЦУКЕН) for layout-tolerant search.

const EN_CHARS: [char; 66] = [
    'q', 'w', 'e', 'r', 't', 'y', 'u', 'i', 'o', 'p', '[', ']', 'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', ';', '\'', 'z', 'x', 'c', 'v', 'b', 'n', 'm', ',', '.', '`',
    'Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P', '{', '}', 'A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L', ':', '"', 'Z', 'X', 'C', 'V', 'B', 'N', 'M', '<', '>', '~',
];
const RU_CHARS: [char; 66] = [
    'й', 'ц', 'у', 'к', 'е', 'н', 'г', 'ш', 'щ', 'з', 'х', 'ъ', 'ф', 'ы', 'в', 'а', 'п', 'р', 'о', 'л', 'д', 'ж', 'э', 'я', 'ч', 'с', 'м', 'и', 'т', 'ь', 'б', 'ю', 'ё',
    'Й', 'Ц', 'У', 'К', 'Е', 'Н', 'Г', 'Ш', 'Щ', 'З', 'Х', 'Ъ', 'Ф', 'Ы', 'В', 'А', 'П', 'Р', 'О', 'Л', 'Д', 'Ж', 'Э', 'Я', 'Ч', 'С', 'М', 'И', 'Т', 'Ь', 'Б', 'Ю', 'Ё',
];

/// Maps each character to the key in the opposite layout (EN QWERTY <-> RU ЙЦУКЕН):
/// `"ашкуа"` -> `"firef"`, `"сркщьу"` -> `"chrome"`, `"ntktuhfv"` -> `"телеграм"`.
pub fn flip_layout(q: &str) -> String {
    q.chars()
        .map(|c| {
            EN_CHARS
                .iter()
                .position(|&x| x == c)
                .map(|i| RU_CHARS[i])
                .or_else(|| RU_CHARS.iter().position(|&x| x == c).map(|i| EN_CHARS[i]))
                .unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::flip_layout;

    #[test]
    fn flips_between_en_and_ru_preserving_case_and_other_chars() {
        assert_eq!(flip_layout("ашкуа"), "firef");
        assert_eq!(flip_layout("сркщьу"), "chrome");
        assert_eq!(flip_layout("ntktuhfv"), "телеграм");
        assert_eq!(flip_layout("Ыфму"), "Save");
        assert_eq!(flip_layout("123 !@#"), "123 !@#");
        assert_eq!(flip_layout(&flip_layout("Firefox 123")), "Firefox 123");
    }
}
