//! Desktop entry point scaffold (M0). The GPUI shell lands with the S1
//! prototype.

fn main() {
    println!("ego-lite-mcp-desktop scaffold");
}

#[cfg(test)]
mod tests {
    #[test]
    fn scaffold_crate_builds() {
        assert_eq!(env!("CARGO_PKG_VERSION"), "0.1.0-internal.1");
    }
}
