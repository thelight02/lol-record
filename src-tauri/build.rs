use pulldown_cmark::{html, Event, Options, Parser};
use std::{env, fs, path::PathBuf};

// Bundle the README from this checkout so About works offline and matches the release.
fn render_readme() {
    println!("cargo:rerun-if-changed=../README.md");
    let source = fs::read_to_string("../README.md").expect("无法读取 README.md");
    let events = Parser::new_ext(&source, Options::ENABLE_GFM).map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Event::Text(raw),
        other => other,
    });
    let mut rendered = String::new();
    html::push_html(&mut rendered, events);
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("readme.html"), rendered).expect("无法生成内置使用说明");
}

fn main() {
    render_readme();
    #[cfg(windows)]
    {
        if env::var("PROFILE").as_deref() == Ok("release") {
            let mut windows = tauri_build::WindowsAttributes::new();
            let manifest = r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;
            windows = windows.app_manifest(manifest);
            let attrs = tauri_build::Attributes::new().windows_attributes(windows);
            tauri_build::try_build(attrs).expect("failed to run build script");
            return;
        }
    }
    tauri_build::build();
}
