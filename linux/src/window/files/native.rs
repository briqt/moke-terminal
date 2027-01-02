// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
};

fn path(value: &Value) -> Option<PathBuf> {
    let p = match value {
        Value::String(name) => PathBuf::from(name),
        Value::Array(_) => PathBuf::from(OsString::from_vec(
            serde_json::from_value(value.clone()).ok()?,
        )),
        _ => return None,
    };
    (p.is_absolute() && !p.as_os_str().as_bytes().contains(&0)).then_some(p)
}

pub(super) fn file_name(file: &gio::File) -> Option<Value> {
    let p = file.path().filter(|s| s.is_absolute())?;
    Some(match p.to_str() {
        Some(s) => s.into(),
        None => json!(p.as_os_str().as_bytes()),
    })
}

fn refused(code: &str) -> Value {
    json!({"status":"refused","code":code})
}

async fn launch(window: &adw::ApplicationWindow, file: PathBuf, reveal: bool) -> Value {
    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(file)));
    let result = if reveal {
        launcher.open_containing_folder_future(Some(window)).await
    } else {
        launcher.set_always_ask(true);
        launcher.launch_future(Some(window)).await
    };
    match result {
        Ok(()) => json!({"status":"ok"}),
        Err(e)
            if e.matches(gtk::DialogError::Dismissed) || e.matches(gio::IOErrorEnum::Cancelled) =>
        {
            json!({"status":"cancelled"})
        }
        Err(e) if e.matches(gio::IOErrorEnum::NotFound) => refused("files.itemMissing"),
        Err(_) => refused("files.localRead"),
    }
}

#[derive(Clone, Copy)]
enum Picker {
    Files,
    Folders,
    Directory,
    SaveAs,
}

impl Picker {
    fn for_operation(op: &str) -> Option<Self> {
        Some(match op {
            "chooseSources" => Self::Files,
            "chooseFolders" => Self::Folders,
            "chooseDirectory" => Self::Directory,
            "saveAs" => Self::SaveAs,
            _ => return None,
        })
    }

    async fn choose(self, window: &adw::ApplicationWindow, name: &str) -> Value {
        let dialog = gtk::FileDialog::new();
        let cancelled = json!({"status":"cancelled"});
        match self {
            Self::Files | Self::Folders => {
                let selection = if matches!(self, Self::Folders) {
                    dialog.set_title(label("uploadFolder"));
                    dialog.select_multiple_folders_future(Some(window)).await
                } else {
                    dialog.set_title(label("upload"));
                    dialog.open_multiple_future(Some(window)).await
                };
                let Ok(files) = selection else {
                    return cancelled;
                };
                let paths = files
                    .iter::<gio::File>()
                    .map(|file| file.ok().as_ref().and_then(file_name))
                    .collect::<Option<Vec<_>>>();
                match paths {
                    Some(paths) if !paths.is_empty() => json!({"status":"sources","paths":paths}),
                    Some(_) => cancelled,
                    None => refused("files.unsupportedItem"),
                }
            }
            Self::Directory | Self::SaveAs => {
                dialog.set_title(label("save"));
                let selection = if matches!(self, Self::Directory) {
                    dialog.select_folder_future(Some(window)).await
                } else {
                    dialog.set_initial_name(Some(name));
                    dialog.save_future(Some(window)).await
                };
                let Ok(file) = selection else {
                    return cancelled;
                };
                let Some(path) = file_name(&file) else {
                    return refused("files.unsupportedItem");
                };
                json!({"status":"destination","path":path})
            }
        }
    }
}

async fn recycle(path: PathBuf) -> Value {
    match gio::File::for_path(path)
        .trash_future(glib::Priority::DEFAULT)
        .await
    {
        Ok(()) => json!({"status":"moved"}),
        Err(e) if e.matches(gio::IOErrorEnum::NotSupported) => json!({"status":"unavailable"}),
        Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => json!({"status":"cancelled"}),
        Err(e) if e.matches(gio::IOErrorEnum::NotFound) => refused("files.itemMissing"),
        Err(e) if e.matches(gio::IOErrorEnum::PermissionDenied) => refused("files.fileDenied"),
        Err(e) if e.matches(gio::IOErrorEnum::ReadOnly) => refused("files.readOnly"),
        Err(_) => refused("files.deleteFailed"),
    }
}

pub(super) struct Job {
    chooser: Option<u64>,
    pub handle: glib::JoinHandle<()>,
}

impl Files {
    pub(super) fn cancel_choosers(&self) {
        let mut jobs = self.actions.jobs.borrow_mut();
        for (id, job) in jobs.extract_if(|_, job| job.chooser.is_some()) {
            let view = job.chooser.unwrap();
            job.handle.abort();
            self.issue(
                view,
                "nativeReply",
                json!({"request":id,"result":{"status":"cancelled"}}),
            );
        }
    }

    pub(super) fn native(self: &Rc<Self>, view: u64, data: Value) {
        let Some(id) = data["request"].as_u64() else {
            return;
        };
        if self.actions.jobs.borrow().contains_key(&id) {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        let window = ui.window.clone();
        let weak = Rc::downgrade(self);
        let picker = Picker::for_operation(text(&data["operation"]));
        let chooser = picker.map(|_| view);
        let handle = glib::spawn_future_local(async move {
            let Some(p) = weak.upgrade() else { return };
            let op = text(&data["operation"]);
            let cancelled = json!({"status":"cancelled"});
            let result = if op != "trash"
                && (p.sent.get() != view
                    || p.current.get() != view
                    || window.visible_dialog().is_some())
            {
                cancelled
            } else if let Some(picker) = picker {
                drop(p);
                picker.choose(&window, text(&data["name"])).await
            } else {
                match op {
                    "copy" => {
                        p.list.clipboard().set_text(text(&data["text"]));
                        json!({"status":"ok"})
                    }
                    "insert" => {
                        if let Some(ui) = p.ui.upgrade()
                            && let Some(expected) = p.actions.input.take()
                            && expected.view == view
                            && expected == ui.pane().focus.get()
                            && !ui.pane().screen.composing()
                            && ui.host.text(expected, text(&data["text"]), false) == protocol::OK
                        {
                            ui.pane().focus_terminal();
                            json!({"status":"ok"})
                        } else {
                            cancelled
                        }
                    }
                    "trash" => match path(&data["path"]) {
                        Some(path) => {
                            drop(p);
                            recycle(path).await
                        }
                        None => refused("files.deleteFailed"),
                    },
                    "launch" | "open" | "reveal" => {
                        let path = if op == "launch" {
                            p.ui.upgrade()
                                .and_then(|ui| ui.host.file_copy(view, data["token"].as_u64()?))
                        } else {
                            path(&data["path"])
                        };
                        drop(p);
                        if let Some(path) = path {
                            launch(&window, path, op == "reveal").await
                        } else {
                            refused("files.itemMissing")
                        }
                    }
                    _ => cancelled,
                }
            };
            if let Some(p) = weak.upgrade()
                && p.actions.jobs.borrow_mut().remove(&id).is_some()
            {
                p.issue(view, "nativeReply", json!({"request":id,"result":result}));
            }
        });
        self.actions
            .jobs
            .borrow_mut()
            .insert(id, Job { chooser, handle });
    }

    pub(super) fn reveal(&self, value: &Value, gone: Option<String>) {
        if let Some(path) = path(value)
            && let Some(ui) = self.ui.upgrade()
        {
            let window = ui.window.clone();
            let weak = Rc::downgrade(&ui);
            glib::spawn_future_local(async move {
                // File managers can open a parent even after its child
                // disappeared. Verify a retained copy before revealing it.
                let result = if gone.is_some()
                    && gio::File::for_path(&path)
                        .query_info_future(
                            "standard::type",
                            gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                            glib::Priority::DEFAULT,
                        )
                        .await
                        .is_err_and(|e| e.matches(gio::IOErrorEnum::NotFound))
                {
                    refused("files.itemMissing")
                } else {
                    launch(&window, path, true).await
                };
                if let Some(ui) = weak.upgrade().filter(|u| !u.closing.get())
                    && let Some(code) = result["code"].as_str()
                {
                    if code == "files.itemMissing"
                        && let Some(note) = gone
                    {
                        ui.error(&note)
                    } else {
                        ui.error(message(code))
                    }
                }
            });
        }
    }
}
