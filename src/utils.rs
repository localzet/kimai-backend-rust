// Utility functions

#[allow(dead_code)]
pub fn format_error(e: &dyn std::error::Error) -> String {
    format!("{}", e)
}
