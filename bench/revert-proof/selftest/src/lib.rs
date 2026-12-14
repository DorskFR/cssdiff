pub fn clamp_width(width: u32) -> u32 {
    width.max(320)
}

pub fn label(pages: usize) -> String {
    format!("{pages} page(s)")
}

#[cfg(test)]
mod tests {
    #[test]
    fn narrow_widths_are_clamped() {
        assert_eq!(super::clamp_width(100), 320);
    }
}
