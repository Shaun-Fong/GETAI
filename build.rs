fn main() {
    println!("cargo:rerun-if-env-changed=VIC_VERSION");
    println!("cargo:rerun-if-changed=icon.ico");

    #[cfg(windows)]
    {
        let mut resource = winres::WindowsResource::new();
        resource.set_icon("icon.ico");
        resource.set("ProductName", "Vic");
        resource.set("FileDescription", "Vic Launcher");
        resource.set("CompanyName", "ShaunFong");
        resource.set("LegalCopyright", "Copyright (c) ShaunFong");
        resource
            .compile()
            .expect("failed to embed the Windows application icon");
    }
}
