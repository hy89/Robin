//! 知更鸟 / Robin —— 本地会议记录与摘要（Tauri 后端入口）。

pub mod adjustments;
pub mod asr;
pub mod audio;
pub mod cancel;
pub mod config;
pub mod diarize;
pub mod export;
pub mod history;
pub mod jobs;
pub mod logging;
pub mod mix;
pub mod recorder;
mod reference;
pub mod session;
mod summary;

use asr::AsrRunner;
use chrono::Local;
use recorder::{Recorder, RecorderState, RecordingOptions};
use serde::Serialize;
use session::SessionPaths;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_opener::OpenerExt;

/// 界面需要的 ASR 运行信息。
#[derive(Debug, Clone, Serialize)]
pub struct AsrInfo {
    /// VAD 工具路径。
    pub executable: String,
    /// VAD 工具 + 模型文件是否齐。
    pub executable_exists: bool,
    pub model: String,
    pub model_exists: bool,
}

/// 一次录音的产物。
#[derive(Debug, Clone, Serialize)]
pub struct RecordingOutcome {
    /// 录音文件完整路径。
    pub recording: String,
    /// 本次会议目录。
    pub directory: String,
    pub duration_secs: f64,
}

/// 导入外部音频的结果。
#[derive(Debug, Clone, Serialize)]
pub struct ImportOutcome {
    /// 新建的会议目录。
    pub directory: String,
    pub transcript: asr::Transcript,
}

/// 界面上要给用户看的三个数据位置（设置页「数据与日志」）。
#[derive(Debug, Clone, Serialize)]
pub struct AppPaths {
    /// 安装目录（程序本体与 `logs/` 所在处）。
    pub install_dir: String,
    /// 会议目录（可在设置里改）。
    pub storage_dir: String,
    /// 运行日志目录。
    pub log_dir: String,
    /// 配置文件所在目录。
    pub config_dir: String,
}

/// 读取配置。
#[tauri::command]
fn get_config() -> Result<config::AppConfig, String> {
    config::load().map_err(|error| error.to_string())
}

/// 保存配置。
///
/// 存储目录变了就重建一次索引，否则侧栏还停留在旧目录的会议列表上。
#[tauri::command(async)]
fn save_config(app_config: config::AppConfig) -> Result<(), String> {
    let previous = config::load().ok().map(|current| current.storage_dir);
    config::save(&app_config).map_err(|error| error.to_string())?;
    if previous.as_ref() != Some(&app_config.storage_dir) {
        reconcile_history(&app_config.storage_dir);
    }
    Ok(())
}

/// 当前 ASR 运行信息（供设置页显示与自检）。
#[tauri::command]
fn asr_info() -> Result<AsrInfo, String> {
    let app_config = config::load().map_err(|error| error.to_string())?;
    // 引擎是否就绪：VAD 工具 + 两个模型文件都在才算齐。
    let executable_exists = app_config.asr_vad_exe.is_file()
        && app_config.asr_model.is_file()
        && app_config.asr_tokens.is_file();
    Ok(AsrInfo {
        executable_exists,
        executable: app_config.asr_vad_exe.display().to_string(),
        model_exists: app_config.asr_model.is_file(),
        model: app_config.asr_model.display().to_string(),
    })
}

/// 内置的会议纪要提示词。设置页的「恢复默认」用它填回输入框。
#[tauri::command]
fn summary_prompt_default() -> String {
    config::default_summary_prompt()
}

/// 界面上要展示的几个数据位置。
#[tauri::command]
fn app_paths() -> AppPaths {
    let app_config = config::load().unwrap_or_default();
    AppPaths {
        install_dir: config::exe_dir().display().to_string(),
        storage_dir: app_config.storage_dir.display().to_string(),
        log_dir: logging::log_dir()
            .unwrap_or_else(|| config::exe_dir().join("logs"))
            .display()
            .to_string(),
        config_dir: config::config_path()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "（未初始化）".into()),
    }
}

/// 在资源管理器里打开日志文件夹。目录不存在就先建出来 ——
/// 用户点这个按钮的时机往往正是「什么都没发生」，不该再给他一个错误。
#[tauri::command(async)]
fn reveal_log_folder<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let dir = logging::log_dir().unwrap_or_else(|| config::exe_dir().join("logs"));
    std::fs::create_dir_all(&dir).map_err(|error| format!("创建日志目录失败：{error}"))?;
    app.opener()
        .reveal_item_in_dir(&dir)
        .map_err(|error| error.to_string())
}

/// 直接打开**当前这个日志文件**（不是目录）。
///
/// 出错弹窗上挂的就是它：用户点一下就该看到这次失败的完整记录，
/// 而不是先开一个目录、再从一堆按天命名的文件里自己找今天那个。
#[tauri::command(async)]
fn open_log_file<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let path = logging::current_file()
        .ok_or_else(|| "还没有生成任何日志文件".to_string())?;
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|error| format!("打开日志文件失败：{error}"))
}

/// 中断指定任务；不传 id 时中断所有正在跑的任务（兼容旧调用）。
///
/// 幂等：没有任务在跑时调用也安全。每个任务有自己的取消令牌，
/// 所以取消上一场的转写不会影响正在进行的录音 / 下一场任务。
#[tauri::command]
fn cancel_job(id: Option<u64>) {
    match id {
        Some(id) => {
            jobs::cancel(id);
        }
        None => jobs::cancel_all(),
    }
}

/// 开始录音。新建一个带时间戳的会议目录。
///
/// 设备选择由界面传入（界面同时会写回配置作为下次默认值）。
/// 标 `async` 是为了放到工作线程：等设备就绪最多可能阻塞 10 秒，不能卡住界面。
///
/// 这里**不写清单**：清单是「这场会议已经录完」的标志，由 `stop_recording` 落笔。
/// 启动失败或录音中途崩溃留下的目录没有清单，也就不会出现在历史里。
#[tauri::command(async)]
fn start_recording(recorder: State<'_, Recorder>, options: RecordingOptions) -> Result<(), String> {
    let app_config = config::load().map_err(|error| error.to_string())?;
    let session = SessionPaths::create(&app_config.storage_dir, Local::now())
        .map_err(|error| error.to_string())?;
    recorder
        .start(session, options)
        .map_err(|error| error.to_string())
}

/// 列出可选的麦克风与扬声器设备。
#[tauri::command(async)]
fn list_audio_devices() -> recorder::AudioDeviceList {
    recorder::list_audio_devices()
}

/// 停止录音并落盘。
///
/// 标 `async` 是为了放到工作线程：同时录了系统声音时要在这里做离线混音，
/// 长录音可能耗时数秒，不能卡住界面。
#[tauri::command(async)]
fn stop_recording(recorder: State<'_, Recorder>) -> Result<RecordingOutcome, String> {
    let snapshot = recorder.snapshot();
    let session = recorder.stop().map_err(|error| error.to_string())?;

    // 音频真的落盘了才写清单 —— 清单就是「这场会议成立」的标志。
    let created = history::folder_created_at(&session.directory);
    let manifest = history::MeetingManifest {
        title: history::folder_name(&session.directory),
        created_at: history::timestamp_at(created),
        created_ts: created.timestamp(),
        updated_at: history::timestamp_at(Local::now()),
        duration_secs: snapshot.duration_secs,
        audio_file: Some("recording.wav".into()),
        source_audio: None,
        // 录音刚停，转写还没跑；这几项由 `persist_transcript` 填。
        transcribe_secs: None,
        summary_secs: None,
        asr_backend: None,
        asr_device: None,
    };
    if let Err(error) = history::write_manifest(&session.directory, &manifest) {
        eprintln!("写入会议清单失败：{error}");
    }
    if let Err(error) = reindex(&session.directory) {
        eprintln!("更新会议索引失败：{error}");
    }

    Ok(RecordingOutcome {
        recording: session.recording.display().to_string(),
        directory: session.directory.display().to_string(),
        duration_secs: snapshot.duration_secs,
    })
}

#[tauri::command]
fn pause_recording(recorder: State<'_, Recorder>) -> Result<(), String> {
    recorder.pause().map_err(|error| error.to_string())
}

#[tauri::command]
fn resume_recording(recorder: State<'_, Recorder>) -> Result<(), String> {
    recorder.resume().map_err(|error| error.to_string())
}

/// 录音状态快照。界面在挂载/切页后用它重新对齐状态。
#[tauri::command]
fn recording_state(recorder: State<'_, Recorder>) -> recorder::RecordingSnapshot {
    recorder.snapshot()
}

/// 详情页发起的后台任务快照；`null` 表示当前没有手动任务在跑。
///
/// 界面切页会卸载详情组件，窗口重载还会丢内存状态 —— 挂载时用它对齐一次，
/// 才能把侧栏的任务条恢复出来。
#[tauri::command]
fn job_state() -> Vec<jobs::Info> {
    jobs::current_all()
}

/// 任务开始登记后统一发 `job-started`（手动任务与后台流水线都发）。
fn emit_job_started<R: Runtime>(app: &AppHandle<R>, job: &jobs::Guard) {
    if let Some(info) = job.info() {
        let _ = app.emit("job-started", &info);
    }
}

/// 任务收尾时统一发 `job-finished`。
///
/// 必须**每条出口**都调一次（成功 / 失败 / 中断），否则前端会一直显示「正在执行」。
/// 手动任务与流水线都发：侧栏靠它维护任务列表并判断是否弹「处理完成」。
fn emit_job_finished<R: Runtime, T>(
    app: &AppHandle<R>,
    job: &jobs::Guard,
    secs: f64,
    result: &Result<T, String>,
) {
    let Some(info) = job.info() else { return };
    let cancelled = result.is_err() && job.is_cancelled();
    let _ = app.emit(
        "job-finished",
        serde_json::json!({
            "id": info.id,
            "kind": info.kind,
            "directory": info.directory,
            "title": info.title,
            "manual": info.manual,
            "cancelled": cancelled,
            "error": if cancelled { None } else { result.as_ref().err().cloned() },
            "secs": secs,
        }),
    );
}

/// 转写一场会议：读目录里清单记录的音频 → 转写 → 落盘 → 更新索引。
///
/// `manual` 由详情页传 `true`：这种情况下任务要出现在侧栏、并且切页后还能找回。
/// 录音 / 导入流水线不传，自己用 `session.phase` 显示进度。
#[tauri::command(async)]
async fn transcribe_meeting<R: Runtime>(
    app: AppHandle<R>,
    directory: String,
    manual: Option<bool>,
    diarize: Option<bool>,
    speakers: Option<u32>,
) -> Result<asr::Transcript, String> {
    let dir = PathBuf::from(&directory);
    let manifest = history::read_manifest(&dir)
        .map_err(|error| format!("{error:#}"))?
        .ok_or_else(|| format!("这场会议缺少 metadata.json：{directory}"))?;
    let audio_name = manifest
        .audio_file
        .ok_or_else(|| format!("这场会议没有关联音频：{directory}"))?;
    let audio = dir.join(audio_name);
    if !audio.is_file() {
        return Err(format!("音频文件不存在：{}", audio.display()));
    }

    // 同一会议目录已有任务时后端会拒绝；不同目录可以并行跑。
    let job = jobs::begin(jobs::Kind::Transcribe, &dir, manual.unwrap_or(false))?;
    emit_job_started(&app, &job);
    let job_id = job.info().map(|info| info.id).unwrap_or(0);
    let cancel = job.cancel_token();
    let started = Instant::now();
    let result = async {
        let (transcript, run) = run_asr(
            &app,
            &audio,
            diarize.unwrap_or(false),
            speakers.unwrap_or(3).clamp(1, 20),
            job_id,
            cancel,
        )
        .await?;
        finish_transcription(&dir, &transcript, &run)?;
        Ok::<_, String>(transcript)
    }
    .await;
    emit_job_finished(&app, &job, started.elapsed().as_secs_f64(), &result);
    result
}

/// 导入一个外部音频：建会议目录 → 拷贝音频 → 转写 → 落盘 → 更新索引。
///
/// 音频会被**拷进**会议目录，这样归档是自包含的：用户之后挪走原文件，
/// 历史里的这场会议仍然能重转写、能打开文件夹、能算时长。
///
/// 落盘扩展名按**识别出的真实容器**来，不跟着用户给的扩展名走 ——
/// 把 `.m4s` 改成 `.mp3` 这种，归档里留个撒谎的后缀没有意义。
#[tauri::command(async)]
async fn import_audio<R: Runtime>(
    app: AppHandle<R>,
    audio_path: String,
    diarize: Option<bool>,
    speakers: Option<u32>,
) -> Result<ImportOutcome, String> {
    let app_config = config::load().map_err(|error| format!("{error:#}"))?;
    let source = PathBuf::from(&audio_path);
    if !source.is_file() {
        return Err(format!("音频文件不存在：{audio_path}"));
    }

    let stem = source
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let session = SessionPaths::create_named(
        &app_config.storage_dir,
        &history::sanitize_folder_name(&stem),
    )
    .map_err(|error| format!("{error:#}"))?;

    let extension = audio::sniff(&source)
        .extension()
        .map(str::to_string)
        .or_else(|| {
            source
                .extension()
                .map(|value| value.to_string_lossy().to_string())
        })
        .unwrap_or_default();
    let audio_name = if extension.is_empty() {
        "source".to_string()
    } else {
        format!("source.{extension}")
    };
    let audio = session.directory.join(&audio_name);
    std::fs::copy(&source, &audio).map_err(|error| format!("拷贝音频失败：{error}"))?;
    logging::info(format!(
        "导入音频：{} → {}（识别出的容器 {}）",
        source.display(),
        audio.display(),
        if extension.is_empty() {
            "未知"
        } else {
            extension.as_str()
        }
    ));

    let now = Local::now();
    history::write_manifest(
        &session.directory,
        &history::MeetingManifest {
            title: if stem.trim().is_empty() {
                history::folder_name(&session.directory)
            } else {
                stem
            },
            created_at: history::timestamp_at(now),
            created_ts: now.timestamp(),
            updated_at: history::timestamp_at(now),
            duration_secs: 0.0,
            audio_file: Some(audio_name),
            source_audio: Some(audio_path.clone()),
            // 转写还没开始，这几项等 `persist_transcript` 落笔。
            transcribe_secs: None,
            summary_secs: None,
            asr_backend: None,
            asr_device: None,
        },
    )
    .map_err(|error| format!("{error:#}"))?;

    // 导入转写同样登记为后台任务：侧栏能看见进度、能取消，且可与别的任务并行。
    let job = jobs::begin(jobs::Kind::Transcribe, &session.directory, false)?;
    emit_job_started(&app, &job);
    let job_id = job.info().map(|info| info.id).unwrap_or(0);
    let cancel = job.cancel_token();
    let started = Instant::now();
    let result = async {
        let (transcript, run) = run_asr(
            &app,
            &audio,
            diarize.unwrap_or(false),
            speakers.unwrap_or(3).clamp(1, 20),
            job_id,
            cancel,
        )
        .await?;
        finish_transcription(&session.directory, &transcript, &run)?;
        Ok::<_, String>(transcript)
    }
    .await;
    emit_job_finished(&app, &job, started.elapsed().as_secs_f64(), &result);
    match result {
        Ok(transcript) => Ok(ImportOutcome {
            directory: session.directory.display().to_string(),
            transcript,
        }),
        Err(error) => {
            // 转写失败（含被用户中断）也要把这场会议放进历史：
            // 音频已经拷进来了，用户在列表里该看到它，状态是「未转写」。
            let _ = reindex(&session.directory);
            Err(error)
        }
    }
}

/// 生成会议纪要：读转写正文 → 可选参考文档 → 调大模型（map-reduce）→ 落盘 → 更新索引。
///
/// `references` 是用户选择的参考文档路径（md / txt / docx 等），`notes` 是直接粘贴的文字；
/// 后端只提取纯文本并截断，作为本次会议的主题 / 背景资料随转写一起交给大模型。
#[tauri::command(async)]
async fn generate_summary<R: Runtime>(
    app: AppHandle<R>,
    directory: String,
    manual: Option<bool>,
    references: Option<Vec<String>>,
    notes: Option<Vec<String>>,
    prompt_override: Option<String>,
) -> Result<String, String> {
    let dir = PathBuf::from(&directory);
    let detail = history::History::open_default()
        .and_then(|db| db.get(&dir))
        .map_err(|error| format!("{error:#}"))?;
    let transcript = detail.transcript_text.trim().to_string();
    if transcript.is_empty() {
        return Err("这场会议还没有转写结果，先转写再生成纪要".into());
    }

    let mut app_config = config::load().map_err(|error| format!("{error:#}"))?;
    if app_config.api_key.trim().is_empty() {
        return Err("还没有配置大模型 API Key，请先到「设置」里填写".into());
    }
    // 本次生成专用的提示词（例如重新转写时填的），只影响这一次，不改设置里的默认值。
    if let Some(prompt) = prompt_override
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        logging::info(format!(
            "本次纪要使用自定义提示词（{} 字符），覆盖默认提示词",
            prompt.chars().count()
        ));
        app_config.summary_prompt = prompt;
    }

    let reference_paths = references.unwrap_or_default();
    let pasted_notes = notes.unwrap_or_default();
    let reference_text = reference::load(&reference_paths, &pasted_notes)
        .map_err(|error| format!("{error:#}"))?
        .unwrap_or_default();
    if !reference_text.is_empty() {
        logging::info(format!(
            "生成纪要附带背景资料：文档 {} 份 / 粘贴 {} 段（共 {} 字符）",
            reference_paths.len(),
            pasted_notes.len(),
            reference_text.chars().count()
        ));
    }

    let job = jobs::begin(jobs::Kind::Summary, &dir, manual.unwrap_or(false))?;
    emit_job_started(&app, &job);
    let job_id = job.info().map(|info| info.id).unwrap_or(0);
    let cancel = job.cancel_token();

    // 只计大模型这一步的耗时 —— 读库、读配置都是毫秒级，混进来反而看不清。
    let started = Instant::now();
    let result = async {
        let client = summary::SummaryClient::new(app_config);
        let handle = app.clone();
        let progress_dir = directory.clone();
        // 取消靠 `select!`：谁先完成听谁的。取消时整个 future 被丢掉，
        // 在途的 HTTP 请求随之断掉（map-reduce 的并发任务也一起没了）。
        let result = tokio::select! {
            result = client.generate_with_progress(&transcript, &reference_text, move |progress| {
                let _ = handle.emit(
                    "summary-progress",
                    serde_json::json!({
                        "id": job_id,
                        "stage": progress.stage.label(),
                        "current": progress.current,
                        "total": progress.total,
                        "directory": progress_dir,
                    }),
                );
            }) => result,
            _ = cancel.wait_cancelled() => Err(anyhow::anyhow!(cancel::CANCELLED_MESSAGE)),
        };
        let markdown = result.map_err(|error| {
            if cancel.is_cancelled() {
                logging::warn(format!("纪要生成被用户中断：{}", dir.display()));
            }
            format!("{error:#}")
        })?;
        let secs = started.elapsed().as_secs_f64();

        // 空正文绝不能落盘：写下空的 `summary.md` 会留下一场「看着有纪要、点进去什么都没有」
        // 的会议，用户还以为是自己没点到。宁可报错，让他知道这次没成功。
        if markdown.trim().is_empty() {
            logging::error(format!(
                "纪要生成中止：模型返回空正文（{}，耗时 {secs:.1}s）",
                dir.display()
            ));
            return Err("模型返回了空内容，纪要没有生成。详细请求与响应见日志。".into());
        }

        history::write_summary(&dir, &markdown, Some(secs))
            .map_err(|error| format!("{error:#}"))?;
        logging::info(format!(
            "纪要已落盘：{}（{:.1}s，{} 字符）",
            dir.join("summary.md").display(),
            secs,
            markdown.chars().count()
        ));
        // 前端靠它把「转写 + 纪要」的总耗时拼出来（两者是先后跑的，所以是相加）。
        let _ = app.emit("summary-finished", serde_json::json!({ "secs": secs }));
        reindex(&dir)?;
        Ok::<String, String>(markdown)
    }
    .await;

    emit_job_finished(&app, &job, started.elapsed().as_secs_f64(), &result);
    result
}

/// 对话调整纪要：按用户这一轮的修改要求修订当前纪要（不是从零重新生成）。
///
/// 以上一份纪要为基础，带上转写原文与可选的会议背景资料，只改用户指出的部分；
/// 结果照常写入 `summary.md`（旧版本会被归档到历史版本）。
#[tauri::command(async)]
async fn refine_summary<R: Runtime>(
    app: AppHandle<R>,
    directory: String,
    instruction: String,
    manual: Option<bool>,
    references: Option<Vec<String>>,
    notes: Option<Vec<String>>,
) -> Result<String, String> {
    let dir = PathBuf::from(&directory);
    let detail = history::History::open_default()
        .and_then(|db| db.get(&dir))
        .map_err(|error| format!("{error:#}"))?;
    let current_summary = detail.summary_markdown.trim().to_string();
    if current_summary.is_empty() {
        return Err("这场会议还没有生成纪要，先生成一份再调整".into());
    }
    let instruction = instruction.trim().to_string();
    if instruction.is_empty() {
        return Err("请先填写调整要求".into());
    }
    let transcript = detail.transcript_text.trim().to_string();
    if transcript.is_empty() {
        return Err("这场会议没有转写内容，无法调整纪要".into());
    }

    let app_config = config::load().map_err(|error| format!("{error:#}"))?;
    if app_config.api_key.trim().is_empty() {
        return Err("还没有配置大模型 API Key，请先到「设置」里填写".into());
    }
    let reference_paths = references.unwrap_or_default();
    let pasted_notes = notes.unwrap_or_default();
    let reference_text = reference::load(&reference_paths, &pasted_notes)
        .map_err(|error| format!("{error:#}"))?
        .unwrap_or_default();

    let previous_turns = adjustments::read(&dir);

    let job = jobs::begin(jobs::Kind::Summary, &dir, manual.unwrap_or(false))?;
    emit_job_started(&app, &job);
    let job_id = job.info().map(|info| info.id).unwrap_or(0);
    let cancel = job.cancel_token();
    let started = Instant::now();
    let result = async {
        let client = summary::SummaryClient::new(app_config);
        let _ = app.emit(
            "summary-progress",
            serde_json::json!({
                "id": job_id,
                "stage": "按要求调整中",
                "current": 0,
                "total": 1,
                "directory": &directory,
            }),
        );
        let result = tokio::select! {
            result = client.refine(&current_summary, &transcript, &reference_text, &instruction, &previous_turns) => result,
            _ = cancel.wait_cancelled() => Err(anyhow::anyhow!(cancel::CANCELLED_MESSAGE)),
        };
        let markdown = result.map_err(|error| {
            if cancel.is_cancelled() {
                logging::warn(format!("纪要调整被用户中断：{}", dir.display()));
            }
            format!("{error:#}")
        })?;
        let secs = started.elapsed().as_secs_f64();
        if markdown.trim().is_empty() {
            logging::error(format!(
                "纪要调整中止：模型返回空正文（{}，耗时 {secs:.1}s）",
                dir.display()
            ));
            return Err("模型返回了空内容，纪要没有调整。详细请求与响应见日志。".into());
        }
        history::write_summary(&dir, &markdown, Some(secs))
            .map_err(|error| format!("{error:#}"))?;
        if let Err(error) = adjustments::append(&dir, &instruction, &markdown) {
            logging::warn(format!("写入调整对话记录失败：{error:#}"));
        }
        logging::info(format!(
            "纪要已按对话要求调整并落盘：{}（{:.1}s，{} 字符）",
            dir.join("summary.md").display(),
            secs,
            markdown.chars().count()
        ));
        let _ = app.emit("summary-finished", serde_json::json!({ "secs": secs }));
        reindex(&dir)?;
        Ok::<String, String>(markdown)
    }
    .await;

    emit_job_finished(&app, &job, started.elapsed().as_secs_f64(), &result);
    result
}

/// 读取某场会议的「对话调整」历史记录（重启应用后仍在）。
#[tauri::command]
fn list_adjustments(directory: String) -> Result<Vec<adjustments::Turn>, String> {
    let dir = PathBuf::from(&directory);
    if !dir.is_dir() {
        return Err(format!("会议目录不存在：{directory}"));
    }
    Ok(adjustments::read(&dir))
}

/// 会议列表，时间倒序；`query` 非空时按标题 + 转写正文过滤。
#[tauri::command(async)]
fn list_meetings(query: Option<String>) -> Result<Vec<history::MeetingSummary>, String> {
    history::History::open_default()
        .and_then(|db| db.list(query.as_deref()))
        .map_err(|error| error.to_string())
}

/// 一场会议的详情（含结构化分段）。
#[tauri::command(async)]
fn get_meeting(directory: String) -> Result<history::MeetingDetail, String> {
    history::History::open_default()
        .and_then(|db| db.get(Path::new(&directory)))
        .map_err(|error| error.to_string())
}

/// 改会议标题。
#[tauri::command(async)]
fn rename_meeting(directory: String, title: String) -> Result<(), String> {
    history::History::open_default()
        .and_then(|db| db.rename(Path::new(&directory), &title))
        .map_err(|error| format!("{error:#}"))
}

/// 录音时在任务栏图标上叠一个红点（Windows）—— 切走窗口、最小化之后，
/// 这是唯一还看得见的「正在录音」提示。停止录音时清除。
///
/// 叠加失败只写日志：它是辅助提示，不该因为它让录音失败。
#[tauri::command]
fn set_recording_badge(window: tauri::WebviewWindow, active: bool) {
    let result = if active {
        let icon = tauri::include_image!("icons/recording-badge.png");
        window.set_overlay_icon(Some(icon))
    } else {
        window.set_overlay_icon(None)
    };
    if let Err(error) = result {
        logging::warn(format!("任务栏角标设置失败：{error}"));
    }
}

/// 复制全文用的纯文本：`[00:01:12] 说话人 1：正文`，一行一段。
///
/// 格式和 Markdown / Word 导出同源（`history::transcript_entries`），
/// 只是段间不空行，粘到聊天工具里更紧凑。
#[tauri::command(async)]
fn transcript_text(directory: String) -> Result<String, String> {
    let detail = history::History::open_default()
        .and_then(|db| db.get(Path::new(&directory)))
        .map_err(|error| format!("{error:#}"))?;
    Ok(detail.transcript_plain())
}

/// 把一场会议导出成 Markdown 或 Word（`.docx`）。
///
/// 格式由**目标路径的扩展名**决定：`.docx` → Word，其它一律 Markdown。
/// 路径由界面用保存对话框拿到，所以用户选哪个格式，文件名就带哪个后缀。
#[tauri::command(async)]
fn export_meeting(
    directory: String,
    target: String,
    summary_version: Option<String>,
) -> Result<(), String> {
    let mut detail = history::History::open_default()
        .and_then(|db| db.get(Path::new(&directory)))
        .map_err(|error| format!("{error:#}"))?;
    // 导出历史版本时，只替换纪要正文；转写始终用当前稿 —— 用户要的是
    // 「这一版纪要 + 现在的转写」，不是把整场会议回滚到过去。
    if let Some(file) = summary_version {
        detail.summary_markdown =
            history::read_summary_version(Path::new(&directory), &file)
                .map_err(|error| format!("{error:#}"))?;
        detail.has_summary = true;
    }
    export::export(&detail, Path::new(&target)).map_err(|error| format!("{error:#}"))
}

/// 列出这场会议的历史纪要版本（最新的在前）。
#[tauri::command(async)]
fn list_summary_versions(directory: String) -> Result<Vec<history::SummaryVersion>, String> {
    history::list_summary_versions(Path::new(&directory)).map_err(|error| format!("{error:#}"))
}

/// 读某一版历史纪要的正文，给「查看 / 复制」用。
#[tauri::command(async)]
fn get_summary_version(directory: String, file: String) -> Result<String, String> {
    history::read_summary_version(Path::new(&directory), &file)
        .map_err(|error| format!("{error:#}"))
}

/// 删掉某一版历史纪要。当前 `summary.md` 不受影响。
#[tauri::command(async)]
fn delete_summary_version(directory: String, file: String) -> Result<(), String> {
    history::delete_summary_version(Path::new(&directory), &file)
        .map_err(|error| format!("{error:#}"))
}

/// 删除整场会议（目录 + 索引行）。路径护栏在 `history::History::remove` 里。
#[tauri::command(async)]
fn delete_meeting(directory: String) -> Result<(), String> {
    let app_config = config::load().map_err(|error| error.to_string())?;
    history::History::open_default()
        .and_then(|db| db.remove(&app_config.storage_dir, Path::new(&directory)))
        .map_err(|error| error.to_string())
}

/// 在资源管理器里定位会议目录。
/// 走 Rust 侧调用而不是前端 `openPath`：ACL 只管 webview → 插件的 IPC，
/// Rust 内部调用不受限，因此不必为任意路径开放 `opener:allow-open-path`。
#[tauri::command(async)]
fn reveal_meeting_folder<R: Runtime>(app: AppHandle<R>, directory: String) -> Result<(), String> {
    let path = PathBuf::from(&directory);
    if !path.is_dir() {
        return Err(format!("会议目录不存在：{directory}"));
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|error| error.to_string())
}

/// 日志目录：**安装目录下的 `logs/`**（和 `Meetings/` 并列，用户一眼能找到）。
///
/// 和会议目录同理，安装到只读位置时创建会失败，这时退回应用数据目录 ——
/// 日志写不出来不该让应用起不来，但也不该悄悄丢掉。
fn default_log_dir(data_dir: &Path) -> PathBuf {
    let installed = config::exe_dir().join("logs");
    match std::fs::create_dir_all(&installed) {
        Ok(()) => installed,
        Err(_) => data_dir.join("logs"),
    }
}

/// 默认会议目录：**安装目录下的 `Meetings`**。
///
/// 放安装目录而不是 `%APPDATA%`，有两个理由：用户一眼能找到录音；安装包装在
/// `...\Robin\` 下，路径天然是 ASCII —— 中文路径传给 FunASR 子进程时会被
/// 按 ANSI 解码成乱码，模型就加载不上了。
///
/// 装到只读位置（比如手动改成 `C:\Program Files`）时创建会失败，这时退回应用
/// 数据目录，免得第一次录音就因为权限问题直接报错。
fn default_storage_dir(data_dir: &Path) -> PathBuf {
    let installed = config::exe_dir().join("Meetings");
    match std::fs::create_dir_all(&installed) {
        Ok(()) => installed,
        Err(error) => {
            eprintln!(
                "安装目录下无法创建 Meetings（{error}），改用应用数据目录：{}",
                data_dir.display()
            );
            data_dir.join("Meetings")
        }
    }
}

/// 跑一次 ASR，并把开始/结束/失败事件广播给界面。
///
/// 音频先过一遍 `audio::prepare_for_asr`：FunASR 只认 wav/mp3/flac，
/// MP4 / M4A 这类容器会在这里解成临时 WAV，函数返回时临时文件自动删掉。
///
/// 返回值里带上这次**实际**用的后端、设备名与耗时：设置里填的是 `auto`，
/// 光看配置说不出跑在哪，界面要显示的就是这个真实结果。
async fn run_asr<R: Runtime>(
    app: &AppHandle<R>,
    audio: &Path,
    diarize: bool,
    speakers: u32,
    job_id: u64,
    cancel: cancel::Token,
) -> Result<(asr::Transcript, asr::RunInfo), String> {
    let app_config = config::load().map_err(|error| format!("{error:#}"))?;
    let diarize_options = diarize.then(|| diarize::Options {
        segmentation: app_config.diarize_segmentation.clone(),
        embedding: app_config.diarize_embedding.clone(),
        speakers,
        fast: true,
        threads: if app_config.asr_threads == 0 {
            4
        } else {
            app_config.asr_threads.min(16) as i32
        },
    });
    let stage_handle = app.clone();
    let runner = AsrRunner {
        vad_exe: app_config.asr_vad_exe.clone(),
        vad: app_config.asr_vad.clone(),
        model: app_config.asr_model.clone(),
        tokens: app_config.asr_tokens.clone(),
        threads: app_config.asr_threads,
        diarize: diarize_options,
        cancel,
        on_stage: Some(std::sync::Arc::new(move |stage: &str| {
            let _ = stage_handle.emit(
                "asr-stage",
                serde_json::json!({ "stage": stage, "id": job_id }),
            );
        })),
    };
    let prepared = audio::prepare_for_asr(audio).map_err(|error| {
        logging::error(format!("音频预处理失败（{}）：{error:#}", audio.display()));
        format!("{error:#}")
    })?;
    let path = prepared.path.clone();
    logging::info(format!(
        "音频就绪：原始={} 实际送入={}",
        audio.display(),
        path.display()
    ));
    let _ = app.emit(
        "asr-started",
        serde_json::json!({ "path": path.display().to_string() }),
    );

    let result = tauri::async_runtime::spawn_blocking(move || runner.transcribe(&path))
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| format!("{error:#}"));

    match result {
        Ok((transcript, run)) => {
            let _ = app.emit(
                "asr-finished",
                serde_json::json!({
                    "backend": run.backend.label(),
                    "device": run.device,
                    "secs": run.secs,
                }),
            );
            Ok((transcript, run))
        }
        Err(message) => {
            let _ = app.emit(
                "asr-failed",
                serde_json::json!({ "error": message.clone() }),
            );
            Err(message)
        }
    }
}

/// 转写成功后落盘并更新索引。顺序很重要：先写转写，再刷新清单，
/// 这样索引看到 `updated_at` 变化时，磁盘上的转写已经是新的了。
fn finish_transcription(
    directory: &Path,
    transcript: &asr::Transcript,
    run: &asr::RunInfo,
) -> Result<(), String> {
    history::persist_transcript(directory, transcript, run).map_err(|error| format!("{error:#}"))?;
    reindex(directory)
}

/// 把单个目录同步进索引。
fn reindex(directory: &Path) -> Result<(), String> {
    history::History::open_default()
        .and_then(|db| db.index_directory(directory))
        .map_err(|error| format!("{error:#}"))
}

/// 全量重建索引（启动时、以及存储目录变更后）。
fn reconcile_history(storage_dir: &Path) {
    match history::History::open_default() {
        Ok(db) => {
            if let Err(error) = db.reconcile(storage_dir) {
                eprintln!("重建会议索引失败：{error}");
            }
        }
        Err(error) => eprintln!("打开会议历史数据库失败：{error}"),
    }
}

/// 每 100ms 汇报一次录音电平与时长；状态变化时额外广播一次。
///
/// 用轮询而不是在采集回调里发事件：采集回调必须保持实时，不能做序列化与 IPC。
fn spawn_recording_reporter(app: &AppHandle) {
    let handle = app.clone();
    std::thread::Builder::new()
        .name("robin-recording-reporter".into())
        .spawn(move || {
            let mut last_state = RecorderState::Idle;
            loop {
                std::thread::sleep(Duration::from_millis(100));
                let snapshot = handle.state::<Recorder>().snapshot();

                if snapshot.state != last_state {
                    last_state = snapshot.state;
                    let _ = handle.emit(
                        "recording-state",
                        serde_json::json!({ "state": snapshot.state }),
                    );
                }

                if snapshot.state != RecorderState::Idle {
                    let _ = handle.emit(
                        "recording-progress",
                        serde_json::json!({
                            "mic_rms": snapshot.mic_rms,
                            "mic_peak": snapshot.mic_peak,
                            "system_rms": snapshot.system_rms,
                            "system_peak": snapshot.system_peak,
                            "capturing_system": snapshot.capturing_system,
                            "duration_secs": snapshot.duration_secs,
                            "paused": snapshot.state == RecorderState::Paused,
                        }),
                    );
                }
            }
        })
        .expect("启动录音状态上报线程失败");
}

/// 启动时在后台建立一次会议索引，别拖慢开窗。
fn spawn_initial_index() {
    std::thread::Builder::new()
        .name("robin-history-index".into())
        .spawn(|| match config::load() {
            Ok(app_config) => reconcile_history(&app_config.storage_dir),
            Err(error) => eprintln!("读取配置失败，跳过建立会议索引：{error}"),
        })
        .expect("启动会议索引线程失败");
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .manage(Recorder::new())
        .setup(|app| {
            let handle = app.handle();

            // 资源目录：打包后是安装目录（Windows）/ Contents/Resources（macOS）。
            if let Ok(resource_dir) = handle.path().resource_dir() {
                config::set_resource_dir(resource_dir);
            }
            // 配置文件路径。
            if let Ok(config_dir) = handle.path().app_config_dir() {
                config::set_config_path(config_dir.join("config.json"));
            }
            // 默认会议存储目录 + 会议历史索引库。
            let data_dir = handle.path().app_data_dir().ok();
            if let Some(data_dir) = &data_dir {
                config::set_default_storage_dir(default_storage_dir(data_dir));
                history::set_db_path(data_dir.join("history.db"));
            }

            // 日志：越早起来越好，后面所有排查都靠它。保留天数从配置读。
            let retention = config::load()
                .map(|app_config| app_config.log_retention_days)
                .unwrap_or_else(|_| config::default_log_retention_days());
            let log_dir = data_dir
                .as_deref()
                .map(default_log_dir)
                .unwrap_or_else(|| config::exe_dir().join("logs"));
            logging::init(log_dir.clone(), retention);
            // release 构建是 `panic = "abort"`：任何一处 panic 都会让进程直接消失，
            // 界面上只表现为「卡一下然后没了」。装个钩子先把话写进日志，
            // 至少下次能从日志里看到是哪个文件第几行崩的。
            std::panic::set_hook(Box::new(|info| {
                let where_ = info
                    .location()
                    .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                    .unwrap_or_else(|| "未知位置".into());
                let message = info
                    .payload()
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| info.payload().downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "无法读取 panic 信息".into());
                logging::error(format!("进程 panic（{where_}）：{message}"));
            }));
            logging::info(format!(
                "启动 Robin {} —— 安装目录 {}，日志目录 {}",
                env!("CARGO_PKG_VERSION"),
                config::exe_dir().display(),
                log_dir.display()
            ));

            spawn_recording_reporter(handle);
            spawn_initial_index();

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            asr_info,
            summary_prompt_default,
            app_paths,
            reveal_log_folder,
            open_log_file,
            cancel_job,
            list_audio_devices,
            start_recording,
            stop_recording,
            pause_recording,
            resume_recording,
            recording_state,
            set_recording_badge,
            job_state,
            transcribe_meeting,
            import_audio,
            generate_summary,
            refine_summary,
            list_adjustments,
            list_meetings,
            get_meeting,
            rename_meeting,
            export_meeting,
            transcript_text,
            list_summary_versions,
            get_summary_version,
            delete_summary_version,
            delete_meeting,
            reveal_meeting_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
