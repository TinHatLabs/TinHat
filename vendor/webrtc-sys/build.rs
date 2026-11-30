// Copyright 2025 LiveKit, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::path::Path;
use std::path::PathBuf;
use std::{env, path, process::Command};

fn main() {
    if env::var("DOCS_RS").is_ok() {
        return;
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let is_desktop = target_os == "linux" || target_os == "windows" || target_os == "macos";

    println!("cargo:rerun-if-env-changed=LK_DEBUG_WEBRTC");
    println!("cargo:rerun-if-env-changed=LK_CUSTOM_WEBRTC");

    let mut rust_files = vec![
        "src/peer_connection.rs",
        "src/peer_connection_factory.rs",
        "src/audio_device_controller.rs",
        "src/media_stream.rs",
        "src/media_stream_track.rs",
        "src/audio_track.rs",
        "src/video_track.rs",
        "src/data_channel.rs",
        "src/frame_cryptor.rs",
        "src/jsep.rs",
        "src/candidate.rs",
        "src/rtp_parameters.rs",
        "src/rtp_sender.rs",
        "src/rtp_receiver.rs",
        "src/rtp_transceiver.rs",
        "src/rtc_error.rs",
        "src/webrtc.rs",
        "src/video_frame.rs",
        "src/video_frame_buffer.rs",
        "src/helper.rs",
        "src/yuv_helper.rs",
        "src/audio_resampler.rs",
        "src/android.rs",
        "src/prohibit_libsrtp_initialization.rs",
        "src/apm.rs",
        "src/audio_mixer.rs",
        "src/packet_trailer.rs",
    ];

    if is_desktop {
        rust_files.push("src/desktop_capturer.rs");
    }

    let mut builder = cxx_build::bridges(rust_files);

    builder.files(&[
        "src/peer_connection.cpp",
        "src/peer_connection_factory.cpp",
        "src/audio_device_controller.cpp",
        "src/media_stream.cpp",
        "src/media_stream_track.cpp",
        "src/audio_track.cpp",
        "src/video_track.cpp",
        "src/data_channel.cpp",
        "src/jsep.cpp",
        "src/candidate.cpp",
        "src/rtp_receiver.cpp",
        "src/rtp_sender.cpp",
        "src/rtp_transceiver.cpp",
        "src/rtp_parameters.cpp",
        "src/rtc_error.cpp",
        "src/webrtc.cpp",
        "src/video_frame.cpp",
        "src/video_frame_buffer.cpp",
        "src/dmabuf_video_frame_buffer.cpp",
        "src/video_encoder_factory.cpp",
        "src/video_decoder_factory.cpp",
        "src/synthetic_audio_device.cpp",
        "src/adm_proxy.cpp",
        "src/audio_resampler.cpp",
        "src/frame_cryptor.cpp",
        "src/global_task_queue.cpp",
        "src/prohibit_libsrtp_initialization.cpp",
        "src/apm.cpp",
        "src/audio_mixer.cpp",
        "src/packet_trailer.cpp",
        "src/tinhat_knobs.cpp",
        "src/tinhat_h264_norm.cpp",
    ]);

    if is_desktop {
        builder.file("src/desktop_capturer.cpp");
    }

    let webrtc_dir = webrtc_sys_build::webrtc_dir();
    let webrtc_include = webrtc_dir.join("include");
    let webrtc_lib = webrtc_dir.join("lib");

    if !webrtc_dir.exists() {
        webrtc_sys_build::download_webrtc().unwrap();
    }

    builder.includes(&[
        path::PathBuf::from("./include"),
        webrtc_include.clone(),
        webrtc_include.join("third_party/abseil-cpp/"),
        webrtc_include.join("third_party/libyuv/include/"),
        webrtc_include.join("third_party/libc++/"),
        // For mac & ios
        webrtc_include.join("sdk/objc"),
        webrtc_include.join("sdk/objc/base"),
    ]);
    builder.define("WEBRTC_APM_DEBUG_DUMP", "0");

    println!("cargo:rustc-link-search=native={}", webrtc_lib.to_str().unwrap());

    for (key, value) in webrtc_sys_build::webrtc_defines() {
        let value = value.as_deref();
        builder.define(key.as_str(), value);
    }

    // Link webrtc library
    println!("cargo:rustc-link-lib=static=webrtc");
    match target_os.as_str() {
        "windows" => {
            println!("cargo:rustc-link-lib=dylib=msdmo");
            println!("cargo:rustc-link-lib=dylib=wmcodecdspuuid");
            println!("cargo:rustc-link-lib=dylib=dmoguids");
            println!("cargo:rustc-link-lib=dylib=crypt32");
            println!("cargo:rustc-link-lib=dylib=iphlpapi");
            println!("cargo:rustc-link-lib=dylib=ole32");
            println!("cargo:rustc-link-lib=dylib=secur32");
            println!("cargo:rustc-link-lib=dylib=winmm");
            println!("cargo:rustc-link-lib=dylib=ws2_32");
            println!("cargo:rustc-link-lib=dylib=strmiids");
            println!("cargo:rustc-link-lib=dylib=d3d11");
            println!("cargo:rustc-link-lib=dylib=gdi32");
            println!("cargo:rustc-link-lib=dylib=dxgi");
            println!("cargo:rustc-link-lib=dylib=dwmapi");
            println!("cargo:rustc-link-lib=dylib=shcore");

            //let path = env::current_dir().unwrap();
            //println!("cargo:rustc-link-search=native={}/vaapi-windows/x64/lib", path.display());
            //println!("cargo:rustc-link-lib=dylib=va");
            //println!("cargo:rustc-link-lib=dylib=va_win32");

            builder
                //.include("./vaapi-windows/DirectX-Headers-1.0/include")
                //.include(path::PathBuf::from("./vaapi-windows/x64/include"))
                //.file("vaapi-windows/DirectX-Headers-1.0/src/dxguids.cpp")
                //.file("src/vaapi/vaapi_display_win32.cpp")
                //.file("src/vaapi/vaapi_h264_encoder_wrapper.cpp")
                //.file("src/vaapi/vaapi_encoder_factory.cpp")
                //.file("src/vaapi/h264_encoder_impl.cpp")
                .flag("/std:c++20")
                //.flag("/wd4819")
                //.flag("/wd4068")
                .flag("/EHsc");

            // PATCH (Tin Hat, windows-port): NVENC/NVDEC on Windows —
            // mirrors the linux arm's block below. Same source files, same
            // USE_NVIDIA_VIDEO_CODEC define consumed by video_{en,de}coder_
            // factory.cpp; the NvCodec sources already carry _WIN32 branches
            // (NvEncoder.cpp GetProcAddress's nvEncodeAPI64.dll itself).
            // CUDA is a headers+import-lib-only dependency: CUDA_PATH is the
            // Windows toolkit convention (CUDA_HOME accepted as fallback).
            // Driver DLLs (nvcuda.dll / nvcuvid.dll) are DELAY-LOADED via
            // workspace .cargo/config.toml so non-NVIDIA machines still run;
            // the factories' LoadLibrary probes gate every cu*/cuvid* call.
            println!("cargo:rerun-if-env-changed=CUDA_PATH");
            let cuda_home = env::var("CUDA_PATH")
                .or_else(|_| env::var("CUDA_HOME"))
                .map(PathBuf::from);
            match cuda_home {
                Ok(cuda) if cuda.join("include").join("cuda.h").exists() => {
                    // Modern CUDA toolkits ship no nvcuvid.lib; synthesize an
                    // import lib from the driver DLL's export table (a stub
                    // import table only — no NVIDIA code is redistributed).
                    // NvDecoder.cpp calls cuvid* directly, so without it the
                    // final link fails — no driver at build time ⇒ skip the
                    // whole block (same graceful skip as linux without cuda.h).
                    match windows_nvcuvid_import_lib() {
                        Some(nvcuvid_dir) => {
                            builder
                                .include(cuda.join("include"))
                                .include("src/nvidia/NvCodec/include")
                                .include("src/nvidia/NvCodec/NvCodec")
                                .file("src/nvidia/NvCodec/NvCodec/NvDecoder/NvDecoder.cpp")
                                .file("src/nvidia/NvCodec/NvCodec/NvEncoder/NvEncoder.cpp")
                                .file("src/nvidia/NvCodec/NvCodec/NvEncoder/NvEncoderCuda.cpp")
                                .file("src/nvidia/av1_encoder_impl.cpp")
                                .file("src/nvidia/h264_encoder_impl.cpp")
                                .file("src/nvidia/h265_encoder_impl.cpp")
                                .file("src/nvidia/h264_decoder_impl.cpp")
                                .file("src/nvidia/h265_decoder_impl.cpp")
                                .file("src/nvidia/nvidia_decoder_factory.cpp")
                                .file("src/nvidia/nvidia_encoder_factory.cpp")
                                .file("src/nvidia/cuda_context.cpp")
                                // PATCH (Tin Hat 12.2.3, win-share-1223): the D3D11-mode NVENC session
                                .file("src/nvidia/NvCodec/NvCodec/NvEncoder/NvEncoderD3D11.cpp")
                                .file("src/nvidia/nvenc_d3d11_input.cpp")
                                // tinhat_knobs.cpp: the real D3D11 upload self-test is in this build
                                .define("TINHAT_NVENC_D3D11", "1")
                                // NvCodec sources test `defined(WIN32)`; MSVC
                                // only predefines _WIN32.
                                .define("WIN32", None)
                                .flag("/wd4996") // deprecated-declarations, as -Wno-deprecated on linux
                                .flag("-DUSE_NVIDIA_VIDEO_CODEC=1");

                            println!(
                                "cargo:rustc-link-search=native={}",
                                cuda.join("lib").join("x64").display()
                            );
                            println!("cargo:rustc-link-search=native={}", nvcuvid_dir.display());
                            println!("cargo:rustc-link-lib=cuda"); // nvcuda.dll import lib (toolkit)
                            println!("cargo:rustc-link-lib=nvcuvid"); // synthesized import lib
                            println!("cargo:rustc-link-lib=delayimp"); // /DELAYLOAD helper
                            println!("cargo:rustc-link-lib=d3d11"); // 12.2.3: the D3D11-mode NVENC session
                            println!("cargo:rustc-link-lib=dxgi");
                        }
                        None => {
                            println!("cargo:warning=nvcuvid.dll not found (NVIDIA driver absent?); building without hardware accelerated video codecs");
                        }
                    }
                }
                _ => {
                    println!("cargo:warning=cuda.h not found (set CUDA_PATH to the CUDA toolkit); building without hardware accelerated video codec support for NVidia GPUs");
                }
            }
        }
        "linux" => {
            println!("cargo:rustc-link-lib=dylib=rt");
            println!("cargo:rustc-link-lib=dylib=dl");
            println!("cargo:rustc-link-lib=dylib=pthread");
            println!("cargo:rustc-link-lib=dylib=m");

            // In order to avoid any ABI mismatches we use the sysroot's headers.
            add_gio_headers(&mut builder);

            // Do not use pkg_config::probe_library, because we only require headers.
            for lib_name in ["glib-2.0", "gobject-2.0", "gio-2.0"] {
                let lib = pkg_config::Config::new().cargo_metadata(false).probe(lib_name).unwrap();
                for path in lib.include_paths {
                    builder.include(path);
                }
            }

            add_lazy_load_so(
                &mut builder,
                "desktop_capturer",
                ["drm", "gbm", "X11", "Xfixes", "Xdamage", "Xrandr", "Xcomposite", "Xext"]
                    .map(String::from)
                    .to_vec(),
            );

            let x86 = target_arch == "x86_64" || target_arch == "i686";
            let arm = target_arch == "aarch64" || target_arch.contains("arm");

            if x86 {
                if let Some(libva_include) = pkg_config::get_variable("libva", "includedir").ok() {
                    // Do not use pkg_config::probe_library because libva is dlopened
                    // and pkg_config::probe_library would link it.
                    builder
                        .include(libva_include)
                        .file("src/vaapi/vaapi_display_drm.cpp")
                        .file("src/vaapi/vaapi_h264_encoder_wrapper.cpp")
                        .file("src/vaapi/vaapi_encoder_factory.cpp")
                        .file("src/vaapi/h264_encoder_impl.cpp")
                        .flag("-DUSE_VAAPI_VIDEO_CODEC=1");

                    add_lazy_load_so(
                        &mut builder,
                        "vaapi",
                        ["va", "va-drm"].map(String::from).to_vec(),
                    );
                } else {
                    println!("cargo:warning=libva not found; building without hardware accelerated video codecs");
                }
            }

            if arm {
                let jetson_mmapi_include = PathBuf::from("/usr/src/jetson_multimedia_api/include");
                if jetson_mmapi_include.exists() {
                    let jetson_classes_dir =
                        PathBuf::from("/usr/src/jetson_multimedia_api/samples/common/classes");

                    builder
                        .include(&jetson_mmapi_include)
                        .include("src/jetson")
                        .file("src/jetson/jetson_mmapi_encoder.cpp")
                        .file("src/jetson/jetson_plane_layout.cpp")
                        .file("src/jetson/h264_encoder_impl.cpp")
                        .file("src/jetson/h265_encoder_impl.cpp")
                        .file("src/jetson/av1_encoder_impl.cpp")
                        .file("src/jetson/jetson_av1_bitstream.cpp")
                        .file("src/jetson/jetson_encoder_factory.cpp")
                        .flag("-DUSE_JETSON_VIDEO_CODEC=1");

                    let mmapi_sources = [
                        "NvElement.cpp",
                        "NvV4l2Element.cpp",
                        "NvV4l2ElementPlane.cpp",
                        "NvVideoEncoder.cpp",
                        "NvBuffer.cpp",
                        "NvLogging.cpp",
                        "NvElementProfiler.cpp",
                    ];
                    for src in &mmapi_sources {
                        let src_path = jetson_classes_dir.join(src);
                        if src_path.exists() {
                            builder.file(&src_path);
                        } else {
                            println!(
                                "cargo:warning=Jetson MMAPI source not found: {}",
                                src_path.display()
                            );
                        }
                    }

                    let tegra_lib_dir = PathBuf::from("/usr/lib/aarch64-linux-gnu/tegra");
                    if tegra_lib_dir.exists() {
                        println!("cargo:rustc-link-search=native={}", tegra_lib_dir.display());
                    }
                    println!("cargo:rustc-link-lib=dylib=nvv4l2");
                    println!("cargo:rustc-link-lib=dylib=nvbufsurface");
                    if tegra_lib_dir.join("libnvbuf_utils.so").exists() {
                        println!("cargo:rustc-link-lib=dylib=nvbuf_utils");
                    }
                    println!("cargo:rustc-link-lib=dylib=v4l2");
                }
            }

            if x86 || arm {
                let cuda_home = PathBuf::from(match env::var("CUDA_HOME") {
                    Ok(p) => p,
                    Err(_) => "/usr/local/cuda".to_owned(),
                });
                let cuda_include_dir = cuda_home.join("include");

                // libcuda and libnvcuvid are dlopened, so do not link them.
                if cuda_include_dir.join("cuda.h").exists() {
                    builder
                        .include(cuda_include_dir)
                        .flag("-Isrc/nvidia/NvCodec/include")
                        .flag("-Isrc/nvidia/NvCodec/NvCodec")
                        .file("src/nvidia/NvCodec/NvCodec/NvDecoder/NvDecoder.cpp")
                        .file("src/nvidia/NvCodec/NvCodec/NvEncoder/NvEncoder.cpp")
                        .file("src/nvidia/NvCodec/NvCodec/NvEncoder/NvEncoderCuda.cpp")
                        .file("src/nvidia/av1_encoder_impl.cpp")
                                .file("src/nvidia/h264_encoder_impl.cpp")
                        .file("src/nvidia/h265_encoder_impl.cpp")
                        .file("src/nvidia/h264_decoder_impl.cpp")
                        .file("src/nvidia/h265_decoder_impl.cpp")
                        .file("src/nvidia/nvidia_decoder_factory.cpp")
                        .file("src/nvidia/nvidia_encoder_factory.cpp")
                        .file("src/nvidia/cuda_context.cpp")
                        .flag("-Wno-deprecated-declarations")
                        .flag("-DUSE_NVIDIA_VIDEO_CODEC=1");

                    add_lazy_load_so(
                        &mut builder,
                        "nvidia",
                        ["cuda", "nvcuvid"].map(String::from).to_vec(),
                    );
                } else {
                    println!("cargo:warning=cuda.h not found; building without hardware accelerated video codec support for NVidia GPUs");
                }
            }

            builder
                .flag("-Wno-changes-meaning")
                .flag("-Wno-deprecated-declarations")
                .flag("-std=c++20");
        }
        "macos" => {
            println!("cargo:rustc-link-lib=framework=Foundation");
            println!("cargo:rustc-link-lib=framework=AVFoundation");
            println!("cargo:rustc-link-lib=framework=CoreAudio");
            println!("cargo:rustc-link-lib=framework=AudioToolbox");
            println!("cargo:rustc-link-lib=framework=Appkit");
            println!("cargo:rustc-link-lib=framework=CoreMedia");
            println!("cargo:rustc-link-lib=framework=CoreGraphics");
            println!("cargo:rustc-link-lib=framework=VideoToolbox");
            println!("cargo:rustc-link-lib=framework=CoreVideo");
            println!("cargo:rustc-link-lib=framework=OpenGL");
            println!("cargo:rustc-link-lib=framework=Metal");
            println!("cargo:rustc-link-lib=framework=MetalKit");
            println!("cargo:rustc-link-lib=framework=QuartzCore");
            println!("cargo:rustc-link-lib=framework=IOKit");
            println!("cargo:rustc-link-lib=framework=IOSurface");
            println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");

            configure_darwin_sysroot(&mut builder);

            builder
                .file("src/objc_video_factory.mm")
                .file("src/objc_video_frame_buffer.mm")
                .flag("-stdlib=libc++")
                .flag("-std=c++20")
                .flag("-Wno-nullability-completeness");
        }
        "ios" => {
            println!("cargo:rustc-link-lib=framework=Foundation");
            println!("cargo:rustc-link-lib=framework=CoreFoundation");
            println!("cargo:rustc-link-lib=framework=AVFoundation");
            println!("cargo:rustc-link-lib=framework=CoreAudio");
            println!("cargo:rustc-link-lib=framework=UIKit");
            println!("cargo:rustc-link-lib=framework=CoreVideo");
            println!("cargo:rustc-link-lib=framework=CoreGraphics");
            println!("cargo:rustc-link-lib=framework=CoreMedia");
            println!("cargo:rustc-link-lib=framework=VideoToolbox");
            println!("cargo:rustc-link-lib=framework=AudioToolbox");
            println!("cargo:rustc-link-lib=framework=OpenGLES");
            println!("cargo:rustc-link-lib=framework=GLKit");
            println!("cargo:rustc-link-lib=framework=Metal");
            println!("cargo:rustc-link-lib=framework=MetalKit");
            println!("cargo:rustc-link-lib=framework=Network");
            println!("cargo:rustc-link-lib=framework=QuartzCore");

            configure_darwin_sysroot(&mut builder);

            builder
                .file("src/objc_video_factory.mm")
                .file("src/objc_video_frame_buffer.mm")
                .flag("-std=c++20");
        }
        "android" => {
            webrtc_sys_build::configure_jni_symbols().unwrap();

            println!("cargo:rustc-link-lib=EGL");
            println!("cargo:rustc-link-lib=OpenSLES");
            println!("cargo:rustc-link-lib=c++_static");
            println!("cargo:rustc-link-lib=c++abi");

            configure_android_sysroot(&mut builder);
            builder.file("src/android.cpp").flag("-std=c++20");
        }
        _ => {
            panic!("Unsupported target, {}", target_os);
        }
    }

    // TODO(theomonnom) Only add this define when building tests
    builder.define("LIVEKIT_TEST", None);
    builder.warnings(false).compile("webrtcsys-cxx");

    for entry in glob::glob("./src/**/*.cpp").unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().display());
    }

    for entry in glob::glob("./src/**/*.mm").unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().display());
    }

    for entry in glob::glob("./include/**/*.h").unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().display());
    }

    // PATCH (Tin Hat 12.2.3): the headers next to the sources too (src/nvidia/*.h, NvCodec/**/*.h, ...). Without them a
    // header-only edit left the compiled objects stale in a kept target: an incremental build (a test build, a lab
    // rebuild) linked the OLD code, and a planted header edit passed its gate unseen (found 2026-11-27).
    for entry in glob::glob("./src/**/*.h").unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().display());
    }

    if target_os.as_str() == "android" {
        copy_libwebrtc_jar(&PathBuf::from(Path::new(&webrtc_dir)));
    }
}

fn copy_libwebrtc_jar(webrtc_dir: &PathBuf) {
    let jar_path = webrtc_dir.join("libwebrtc.jar");
    let output_path = get_output_path();
    let output_jar_path = output_path.join("libwebrtc.jar");
    let res = std::fs::copy(jar_path, output_jar_path);
    if let Err(e) = res {
        println!("Failed to copy libwebrtc.jar: {}", e);
    }
}

fn get_output_path() -> PathBuf {
    let manifest_dir_string = env::var("CARGO_MANIFEST_DIR").unwrap();
    let build_type = env::var("PROFILE").unwrap();
    let build_target = env::var("TARGET").unwrap();
    let path =
        Path::new(&manifest_dir_string).join("../target").join(build_target).join(build_type);
    return PathBuf::from(path);
}

fn configure_darwin_sysroot(builder: &mut cc::Build) {
    let target_os = webrtc_sys_build::target_os();

    let sdk = match target_os.as_str() {
        "mac" => "macosx",
        "ios-device" => "iphoneos",
        "ios-simulator" => "iphonesimulator",
        _ => panic!("Unsupported target_os: {}", target_os),
    };

    let clang_rt = match target_os.as_str() {
        "mac" => "clang_rt.osx",
        "ios-device" => "clang_rt.ios",
        "ios-simulator" => "clang_rt.iossim",
        _ => panic!("Unsupported target_os: {}", target_os),
    };

    println!("cargo:rustc-link-lib={}", clang_rt);
    println!("cargo:rustc-link-arg=-ObjC");

    let sysroot = Command::new("xcrun").args(["--sdk", sdk, "--show-sdk-path"]).output().unwrap();

    let sysroot = String::from_utf8_lossy(&sysroot.stdout);
    let sysroot = sysroot.trim();

    let search_dirs = Command::new("cc").arg("--print-search-dirs").output().unwrap();

    let search_dirs = String::from_utf8_lossy(&search_dirs.stdout);
    for line in search_dirs.lines() {
        if line.contains("libraries: =") {
            let path = line.split('=').nth(1).unwrap();
            let path = format!("{}/lib/darwin", path);
            println!("cargo:rustc-link-search={}", path);
        }
    }

    builder.flag(format!("-isysroot{}", sysroot).as_str());
}

fn configure_android_sysroot(builder: &mut cc::Build) {
    let toolchain = webrtc_sys_build::android_ndk_toolchain().unwrap();
    let sysroot = toolchain.join("sysroot").canonicalize().unwrap();
    builder.flag(format!("-isysroot{}", sysroot.display()).as_str());
}

// PATCH (Tin Hat, windows-port): synthesize an import lib for the driver's
// nvcuvid.dll (modern CUDA toolkits ship no nvcuvid.lib). dumpbin + lib come
// from the same MSVC env cargo already needs. Returns the dir containing the
// generated nvcuvid.lib, or None when the driver DLL / tools are absent.
#[allow(dead_code)] // only called from the "windows" match arm
fn windows_nvcuvid_import_lib() -> Option<PathBuf> {
    let out_dir = PathBuf::from(env::var("OUT_DIR").ok()?);
    let lib_path = out_dir.join("nvcuvid.lib");
    if lib_path.exists() {
        return Some(out_dir);
    }
    let sysroot = env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_owned());
    let dll = PathBuf::from(&sysroot).join("System32").join("nvcuvid.dll");
    if !dll.exists() {
        return None;
    }
    let exports = Command::new("dumpbin").args(["/nologo", "/exports"]).arg(&dll).output().ok()?;
    if !exports.status.success() {
        println!("cargo:warning=dumpbin /exports nvcuvid.dll failed (not in an MSVC env?)");
        return None;
    }
    let text = String::from_utf8_lossy(&exports.stdout);
    let mut def = String::from("LIBRARY nvcuvid.dll\nEXPORTS\n");
    let mut count = 0usize;
    for line in text.lines() {
        // export rows: "  ordinal  hint  RVA  name"
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 4
            && cols[0].bytes().all(|b| b.is_ascii_digit())
            && cols[3].starts_with("cuvid")
        {
            def.push_str(cols[3]);
            def.push('\n');
            count += 1;
        }
    }
    if count == 0 {
        println!("cargo:warning=no cuvid* exports parsed from nvcuvid.dll");
        return None;
    }
    let def_path = out_dir.join("nvcuvid.def");
    std::fs::write(&def_path, def).ok()?;
    let status = Command::new("lib")
        .arg("/nologo")
        .arg(format!("/def:{}", def_path.display()))
        .arg("/machine:x64")
        .arg(format!("/out:{}", lib_path.display()))
        .status()
        .ok()?;
    if !status.success() {
        println!("cargo:warning=lib /def for nvcuvid.dll failed");
        return None;
    }
    Some(out_dir)
}

fn add_lazy_load_so(builder: &mut cc::Build, name: &str, libraries: Vec<String>) {
    let target_arch = webrtc_sys_build::target_arch();
    for lib_name in libraries {
        let mut arch_dir = "x86_64-linux-gnu";
        if target_arch.contains("arm64") {
            arch_dir = "aarch64-linux-gnu";
        }
        let implib_file_c_name = "src/lazy_load_deps_for/".to_owned()
            + name
            + "/"
            + arch_dir
            + "/lib"
            + &lib_name
            + ".so.init.c";
        let implib_file_asm_name = "src/lazy_load_deps_for/".to_owned()
            + name
            + "/"
            + arch_dir
            + "/lib"
            + &lib_name
            + ".so.tramp.S";
        builder.file(implib_file_c_name).file(implib_file_asm_name);
    }
}

fn add_gio_headers(builder: &mut cc::Build) {
    let webrtc_dir = webrtc_sys_build::webrtc_dir();
    let target_arch = webrtc_sys_build::target_arch();
    let target_arch_sysroot = match target_arch.as_str() {
        "arm64" => "arm64",
        "x64" => "amd64",
        _ => panic!("unsupported arch"),
    };
    let sysroot_path = format!("include/build/linux/debian_bullseye_{target_arch_sysroot}-sysroot");
    let sysroot = webrtc_dir.join(sysroot_path);
    let glib_path = sysroot.join("usr/include/glib-2.0");
    println!("cargo:info=add_gio_headers {}", glib_path.display());

    builder.include(&glib_path);
    let arch_specific_path = match target_arch.as_str() {
        "x64" => "x86_64-linux-gnu",
        "arm64" => "aarch64-linux-gnu",
        _ => panic!("unsupported target"),
    };

    let glib_path_config = sysroot.join("usr/lib");
    let glib_path_config = glib_path_config.join(arch_specific_path);
    let glib_path_config = glib_path_config.join("glib-2.0/include");
    builder.include(&glib_path_config);
}
