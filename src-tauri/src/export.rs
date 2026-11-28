use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
struct Span {
    start: u64,
    end: u64,
} // milliseconds relative to BOTH game start and video start

fn segments(events_ms: &[u64], duration: u64) -> Result<Vec<Span>, String> {
    let mut events = events_ms.to_vec();
    events.sort_unstable();
    if events.is_empty() {
        return Err("本局没有击杀或助攻。".into());
    }
    if duration == 0 || events.last().is_some_and(|&t| t > duration) {
        return Err("事件超出录像时长，请使用英雄时刻录制的完整对局。".into());
    }
    let mut groups: Vec<(u64, u64)> = Vec::new();
    for t in events {
        if let Some(g) = groups.last_mut() {
            if t - g.1 <= 13_000 {
                g.1 = t;
                continue;
            }
        } // 7s lead + 4s tail + at most 2s between clips
        groups.push((t, t));
    }
    let count = groups.len();
    let mut out: Vec<Span> = Vec::new();
    for (i, (first, last)) in groups.into_iter().enumerate() {
        let start = first.saturating_sub(if i + 1 == count { 20_000 } else { 7_000 });
        let end = last.saturating_add(4_000).min(duration);
        if let Some(prev) = out.last_mut() {
            if start <= prev.end + 2_000 {
                prev.end = end;
                continue;
            }
        }
        out.push(Span { start, end });
    }
    Ok(out)
}

pub fn export(video: &Path, times: &[u64]) -> Result<PathBuf, String> {
    let dir = crate::outputs::directory(video)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建集锦目录：{e}"))?;
    let tmp = tempfile::Builder::new()
        .prefix(".render-")
        .suffix(".mp4")
        .tempfile_in(&dir)
        .map_err(|e| format!("无法创建导出文件：{e}"))?
        .into_temp_path();
    render(video, &tmp, times)?;
    if tmp.metadata().map_err(|e| e.to_string())?.len() == 0 {
        return Err("编码器未生成视频。".into());
    }
    // Publish only the completed file; leave original and previous exports untouched.
    let mut tmp = tmp;
    for i in 1.. {
        let dest = dir.join(crate::outputs::filename(video, i)?);
        match tmp.persist_noclobber(&dest) {
            Ok(()) => return Ok(dest),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.path,
            Err(e) => return Err(format!("无法保存集锦：{}", e.error)),
        }
    }
    unreachable!()
}

#[cfg(windows)]
fn render(video: &Path, dest: &Path, times: &[u64]) -> Result<(), String> {
    use windows::{
        core::HSTRING,
        Foundation::TimeSpan,
        Media::{
            Editing::{MediaClip, MediaComposition, MediaTrimmingPreference},
            MediaProperties::{MediaEncodingProfile, VideoEncodingQuality},
            Transcoding::TranscodeFailureReason,
        },
        Storage::StorageFile,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };
    let err = |e: windows::core::Error| format!("Windows 媒体组件：{e}");
    // Runs on a blocking worker, never the WebView/UI thread. Balance even S_FALSE.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(err)?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    let _apartment = Apartment;
    let open = |p: &Path| StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_os_str()))?.get();
    let src = open(video).map_err(err)?;
    let original = MediaClip::CreateFromFileAsync(&src)
        .and_then(|op| op.get())
        .map_err(|e| format!("无法读取完整的 MP4（可能仍在录制）：{e}"))?;
    let ticks = original.OriginalDuration().map_err(err)?.Duration;
    let ranges = segments(times, ticks.max(0) as u64 / 10_000)?;
    let composition = MediaComposition::new().map_err(err)?;
    let clips = composition.Clips().map_err(err)?;
    for span in ranges {
        let clip = original.Clone().map_err(err)?;
        clip.SetTrimTimeFromStart(TimeSpan {
            Duration: span.start as i64 * 10_000,
        })
        .map_err(err)?;
        clip.SetTrimTimeFromEnd(TimeSpan {
            Duration: ticks - span.end as i64 * 10_000,
        })
        .map_err(err)?;
        clips.Append(&clip).map_err(err)?;
    }
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p).map_err(err)?;
    let output = profile.Video().map_err(err)?;
    let source = original.GetVideoEncodingProperties().map_err(err)?;
    output.SetWidth(source.Width().map_err(err)?).map_err(err)?;
    output
        .SetHeight(source.Height().map_err(err)?)
        .map_err(err)?;
    let fps = source.FrameRate().map_err(err)?;
    let out_fps = output.FrameRate().map_err(err)?;
    out_fps
        .SetNumerator(fps.Numerator().map_err(err)?)
        .map_err(err)?;
    out_fps
        .SetDenominator(fps.Denominator().map_err(err)?)
        .map_err(err)?;
    output.SetBitrate(5_000_000).map_err(err)?;
    profile
        .Audio()
        .and_then(|a| a.SetBitrate(128_000))
        .map_err(err)?;
    let dest = open(dest).map_err(err)?;
    let reason = composition
        .RenderToFileWithProfileAsync(&dest, MediaTrimmingPreference::Precise, &profile)
        .and_then(|op| op.get())
        .map_err(err)?;
    if reason != TranscodeFailureReason::None {
        return Err(format!(
            "Windows 无法编码 MP4（{reason:?}）。请检查系统媒体组件及磁盘空间。"
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
fn render(_: &Path, _: &Path, _: &[u64]) -> Result<(), String> {
    Err("英雄时刻集锦导出需要 Windows 媒体组件。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn direct_clock_and_final_fight() {
        assert_eq!(
            segments(&[90_000, 30_000, 94_000], 97_000).unwrap(),
            [
                Span {
                    start: 23_000,
                    end: 34_000
                },
                Span {
                    start: 70_000,
                    end: 97_000
                }
            ]
        );
    }
    #[test]
    fn clamp_and_merge_after_extending_last() {
        assert_eq!(
            segments(&[1_000, 23_000, 25_000], 27_000).unwrap(),
            [Span {
                start: 0,
                end: 27_000
            }]
        );
    }
    #[test]
    fn no_empty_or_out_of_bounds_export() {
        assert!(segments(&[], 100).is_err());
        assert!(segments(&[101], 100).is_err());
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "Set LOL_RECORD_TEST_MP4 to an absolute path to a video of at least 45 seconds"]
    fn render_native_mp4() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("集锦.mp4");
        std::fs::File::create(&dest).unwrap();
        let input = PathBuf::from(std::env::var_os("LOL_RECORD_TEST_MP4").unwrap());
        render(&input, &dest, &[10_000, 40_000]).unwrap();
        use windows::{
            core::HSTRING,
            Media::Editing::MediaClip,
            Storage::StorageFile,
            Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        };
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.unwrap();
        let properties = |path: &Path| {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
                .unwrap()
                .get()
                .unwrap();
            let clip = MediaClip::CreateFromFileAsync(&file)
                .unwrap()
                .get()
                .unwrap();
            let video = clip.GetVideoEncodingProperties().unwrap();
            let fps = video.FrameRate().unwrap();
            let spec = (
                video.Width().unwrap(),
                video.Height().unwrap(),
                fps.Numerator().unwrap() as f64 / fps.Denominator().unwrap() as f64,
                clip.EmbeddedAudioTracks().unwrap().Size().unwrap(),
            );
            (clip.OriginalDuration().unwrap().Duration / 10_000, spec)
        };
        let (duration, result) = properties(&dest);
        let (_, source) = properties(&input);
        unsafe { RoUninitialize() };
        assert!(
            duration.abs_diff(35_000) < 150,
            "unexpected duration: {duration} ms"
        );
        assert_eq!(result, source, "dimensions, fps and game audio track");

        // Exercise publication and post-export management on a temporary recording,
        // never in the user's recording directory.
        let output = export(&dest, &[10_000, 28_000]).unwrap();
        let receipt = crate::outputs::Artifact::capture(&dest, &output).unwrap();
        let stored = serde_json::to_vec(&receipt).unwrap();
        let restored: crate::outputs::Artifact = serde_json::from_slice(&stored).unwrap();
        assert_eq!(restored.resolve(&dest).unwrap(), output);
        std::fs::remove_file(restored.resolve(&dest).unwrap()).unwrap();
        assert!(restored.resolve(&dest).is_err());
        assert!(dest.is_file());
    }
}
