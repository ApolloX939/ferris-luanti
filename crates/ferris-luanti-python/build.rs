//! Links as a Python extension module needs to (macOS in particular).

fn main() {
    pyo3_build_config::add_extension_module_link_args();
}
