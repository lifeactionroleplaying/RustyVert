use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=../third_party/ffmpeg");
    println!("cargo:rerun-if-changed=../third_party/ai");
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap();
    copy_runtime("ffmpeg", "Video und Audio gehen nur mit ffmpeg im PATH");
    copy_runtime("ai", "Hintergrund entfernen geht nicht");
}

/// third_party\<name> nach target\<profil>\<name> kopieren, damit die Exe es findet.
fn copy_runtime(name: &str, missing: &str) {
    let source = PathBuf::from("../third_party").join(name);
    let Ok(files) = std::fs::read_dir(&source) else {
        println!("cargo:warning=third_party/{name} fehlt: {missing}");
        return;
    };
    // OUT_DIR liegt unter target\<profil>\build\…
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let Some(profile) = out.ancestors().find(|p| p.join("deps").is_dir() || p.ends_with(std::env::var("PROFILE").unwrap())) else {
        return;
    };
    let target = profile.join(name);
    std::fs::create_dir_all(&target).unwrap();
    for file in files.flatten() {
        let to = target.join(file.file_name());
        let same = to.metadata().is_ok_and(|m| file.metadata().is_ok_and(|s| s.len() == m.len()));
        if !same {
            std::fs::copy(file.path(), to).unwrap();
        }
    }
}
