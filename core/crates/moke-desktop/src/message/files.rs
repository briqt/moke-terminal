// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

use super::Entry;

pub(super) const TEXTS: &[Entry] = &[
    Entry(
        &["files.pathNotFound"],
        "找不到此目录。",
        "Folder not found.",
    ),
    Entry(
        &["files.invalidPath"],
        "请输入完整路径。",
        "Enter an absolute path.",
    ),
    Entry(&["files.ui.file"], "文件", "File"),
    Entry(&["files.ui.title"], "文件", "Files"),
    Entry(&["files.ui.local"], "本机", "Local"),
    Entry(&["files.ui.parent"], "上级目录", "Parent Folder"),
    Entry(&["files.ui.home"], "主目录", "Home Folder"),
    Entry(&["files.ui.root"], "根目录", "Root Folder"),
    Entry(&["files.ui.location"], "输入路径", "Go to Folder"),
    Entry(&["files.ui.filter"], "筛选", "Filter"),
    Entry(
        &["files.ui.filterHere"],
        "筛选当前目录",
        "Filter This Folder",
    ),
    Entry(
        &["files.ui.follow"],
        "回到终端目录",
        "Go to Terminal Folder",
    ),
    Entry(&["files.ui.more"], "更多", "More"),
    Entry(&["files.ui.refresh"], "刷新", "Refresh"),
    Entry(&["files.ui.newFolder"], "新建目录", "New Folder"),
    Entry(&["files.ui.newFile"], "新建文件", "New File"),
    Entry(&["files.ui.upload"], "上传文件…", "Upload Files…"),
    Entry(&["files.ui.uploadFolder"], "上传目录…", "Upload Folders…"),
    Entry(&["files.ui.chooseUploads"], "选择要上传的目录", "Choose Folders to Upload"),
    Entry(&["files.ui.uploadAction"], "上传", "Upload"),
    Entry(&["files.ui.chooseDownload"], "选择下载位置", "Choose Download Location"),
    Entry(&["files.ui.downloadHere"], "下载到此处", "Download Here"),
    Entry(&["files.ui.issues"], "查看", "View"),
    Entry(&["files.skipped"], "已跳过。", "Skipped."),
    Entry(
        &["files.tooDeep"],
        "目录层级过多。",
        "Too many nested folders.",
    ),
    Entry(
        &["files.savedSeparately"],
        "原件未替换，已另存。",
        "The original was not replaced. A separate copy was saved.",
    ),
    Entry(&["files.ui.sort"], "排序方式", "Sort By"),
    Entry(&["files.ui.name"], "名称", "Name"),
    Entry(&["files.ui.time"], "修改时间", "Date Modified"),
    Entry(&["files.ui.size"], "大小", "Size"),
    Entry(&["files.ui.hidden"], "显示隐藏文件", "Show Hidden Files"),
    Entry(&["files.ui.copyFolder"], "复制当前路径", "Copy Folder Path"),
    Entry(&["files.ui.finder"], "在访达中显示", "Show in Finder"),
    Entry(
        &["files.ui.manager"],
        "在文件管理器中显示",
        "Show in File Manager",
    ),
    Entry(
        &["files.ui.explorer"],
        "在资源管理器中显示",
        "Show in File Explorer",
    ),
    Entry(&["files.ui.open"], "打开", "Open"),
    Entry(&["files.ui.preview"], "预览", "Preview"),
    Entry(&["files.ui.external"], "用其他应用打开", "Open With"),
    Entry(&["files.ui.download"], "下载", "Download"),
    Entry(&["files.ui.save"], "下载到…", "Download To…"),
    Entry(&["files.ui.copy"], "复制路径", "Copy Path"),
    Entry(
        &["files.ui.insert"],
        "插入路径到终端",
        "Insert Path in Terminal",
    ),
    Entry(&["files.ui.rename"], "重命名", "Rename"),
    Entry(&["files.ui.delete"], "删除", "Delete"),
    Entry(&["files.ui.deleteRemote"], "删除…", "Delete…"),
    Entry(&["files.ui.link"], "符号链接", "Symbolic Link"),
    Entry(&["files.ui.folder"], "目录", "Folder"),
    Entry(&["files.ui.picture"], "图片", "Image"),
    Entry(&["files.ui.offline"], "未下载", "Not Downloaded"),
    Entry(&["files.ui.permissions"], "权限", "Permissions"),
    Entry(&["files.ui.path"], "路径", "Path"),
    Entry(&["files.ui.stop"], "停止", "Stop"),
    Entry(&["files.ui.quitAnyway"], "仍要退出", "Quit Anyway"),
    Entry(
        &["files.ui.quitUnverified"],
        "无法确认传输是否已停止，退出后可能无法继续。",
        "Couldn’t confirm that transfers have stopped. You may not be able to resume after quitting.",
    ),
    Entry(
        &["files.ui.tooMany", "commandTooLarge"],
        "所选项目过多，请分批操作。",
        "Too many items selected. Try a smaller group.",
    ),
    Entry(&["files.ui.retry"], "重试", "Retry"),
    Entry(&["files.ui.resume"], "继续", "Resume"),
    Entry(&["files.ui.remove"], "移除", "Remove"),
    Entry(&["files.ui.queued"], "等待中", "Queued"),
    Entry(&["files.ui.transfers"], "传输", "Transfers"),
    Entry(
        &["files.ui.clear"],
        "清空传输记录",
        "Clear Transfer History",
    ),
    Entry(&["files.ui.copyTo"], "复制到", "Copy to"),
    Entry(&["files.ui.uploadTo"], "上传到", "Upload to"),
    Entry(&["files.ui.reload"], "重新加载", "Reload"),
    Entry(&["files.ui.wrap"], "自动换行", "Wrap Lines"),
    Entry(&["files.ui.find"], "查找", "Find"),
    Entry(&["files.ui.back"], "返回列表", "Back to List"),
    Entry(&["files.ui.zoom"], "切换图片大小", "Toggle Image Size"),
    Entry(
        &["files.ui.imageError"],
        "无法显示此图片。",
        "Couldn’t display this image.",
    ),
    Entry(
        &["files.skippedSources"],
        "已跳过链接和无法读取的文件。",
        "Links and unreadable files were skipped.",
    ),
    Entry(
        &["files.trashUnchanged"],
        "此项目仍在原处。",
        "The item is still in its original location.",
    ),
    Entry(
        &["files.skipLocalFolder"],
        "暂不支持复制目录。",
        "Copying folders isn't supported yet.",
    ),
    Entry(
        &["files.remoteItemDenied"],
        "服务器拒绝访问此项目。",
        "The server denied access to this item.",
    ),
    Entry(
        &["files.downloadFolder"],
        "此项目是目录，请从列表选择目录下载。",
        "This item is a folder. Select it in the list to download it.",
    ),
    Entry(
        &["files.itemChanged"],
        "此项目或所在目录已变化。",
        "This item or its folder changed.",
    ),
    Entry(
        &["files.keyChanged"],
        "服务器的主机密钥与读取列表时不同，可能不是同一台服务器。",
        "The host key differs from when this list was loaded. It may be another server.",
    ),
    Entry(
        &["files.pathNotCopyable"],
        "无法将此路径复制为文本。",
        "Can't copy this path as text.",
    ),
    Entry(
        &["files.restartUpload"],
        "重新上传？远端已有的同名文件将被覆盖。",
        "Upload again? This will overwrite the existing remote file.",
    ),
    Entry(
        &["files.restartDownload"],
        "重新下载到新文件？现有文件会保留。",
        "Download again to a new file? The existing file will be kept.",
    ),
    Entry(
        &["files.unsavedExit", "files.recordsLocked"],
        "下载进度未保存，退出后无法继续。",
        "Download progress wasn't saved. You won't be able to resume after quitting.",
    ),
    Entry(&["files.unknownEncoding"], "未知编码", "Unknown encoding"),
    Entry(&["files.loading"], "正在读取…", "Loading…"),
    Entry(&["files.empty"], "空目录", "Empty folder"),
    Entry(&["files.onlyHidden"], "仅有隐藏文件", "Only hidden files"),
    Entry(&["files.noMatches"], "无匹配的文件", "No matches"),
    Entry(
        &["files.remoteDenied"],
        "服务器拒绝访问此目录。",
        "The server denied access to this folder.",
    ),
    Entry(
        &["files.localDenied"],
        "没有访问此目录的权限。",
        "You don't have permission to open this folder.",
    ),
    Entry(
        &["files.folderMissing"],
        "此目录已不存在。",
        "This folder no longer exists.",
    ),
    Entry(
        &["files.locationTimeout"],
        "此位置未响应。",
        "This location isn't responding.",
    ),
    Entry(
        &["files.diskDisconnected"],
        "此磁盘已断开。",
        "This disk was disconnected.",
    ),
    Entry(
        &["files.disconnected"],
        "连接已断开，重新连接后可查看文件。",
        "Disconnected. Reconnect to view files.",
    ),
    Entry(
        &["files.signIn"],
        "登录后可查看文件。",
        "Log in to view files.",
    ),
    Entry(
        &["files.channelLimit"],
        "服务器限制了此连接的通道数，无法打开文件。请关闭其他转发或文件传输后重试。",
        "The server limits channels on this connection. Close other forwards or transfers, then try again.",
    ),
    Entry(
        &["files.localSsh"],
        "此主机由本机 ssh 连接，无法查看文件。",
        "Files are unavailable for hosts connected through local ssh.",
    ),
    Entry(
        &["files.telnet"],
        "Telnet 会话不支持文件传输。",
        "Telnet sessions don't support file transfer.",
    ),
    Entry(
        &["files.homeFallback"],
        "无法获取终端的当前目录，已显示主目录。",
        "The terminal's folder isn't available. Showing the home folder.",
    ),
    Entry(
        &["files.stale"],
        "此项目或所在目录已变化，未做任何更改。",
        "This item or its folder changed. Nothing was done.",
    ),
    Entry(
        &["files.serverChanged"],
        "服务器的主机密钥与读取列表时不同，可能不是同一台服务器，未做任何更改。",
        "The host key differs from when this list was loaded. It may be another server. Nothing was done.",
    ),
    Entry(
        &["files.unknownReloaded"],
        "无法确认操作是否完成，已重新读取列表。",
        "Couldn't confirm whether the operation finished. The list was reloaded.",
    ),
    Entry(
        &["files.unknownPending"],
        "无法确认操作是否完成，请刷新后查看。",
        "Couldn't confirm whether the operation finished. Refresh to check.",
    ),
    Entry(
        &["files.inUse"],
        "文件正被其他程序使用。",
        "The file is in use by another program.",
    ),
    Entry(&["files.full"], "磁盘空间不足。", "Not enough disk space."),
    Entry(
        &["files.deleteIncomplete"],
        "目录未完全删除，部分内容可能已删除。",
        "The folder wasn't fully deleted. Some of its contents may be gone.",
    ),
    Entry(
        &["files.invalidName"],
        "名称无效，不能包含斜杠或换行，也不能是 . 或 ..。",
        "Names can't contain a slash or line break, or be . or ..",
    ),
    Entry(
        &["files.invalidWindowsName"],
        "名称无效，不能包含 \\ / : * ? \" < > |，也不能以空格或句点结尾。",
        "Names can't contain \\ / : * ? \" < > | or end with a space or period.",
    ),
    Entry(
        &["files.exists"],
        "已有同名文件或目录。",
        "A file or folder with this name already exists.",
    ),
    Entry(
        &["files.unsupportedLocation"],
        "此位置不支持重命名、删除等操作。",
        "You can't rename, delete or change items in this location.",
    ),
    Entry(
        &["files.openedCopy"],
        "已打开只读副本，更改不会传回服务器。",
        "Opened a read-only copy. Changes won't be sent back to the server.",
    ),
    Entry(&["files.fileChanged"], "文件已更改", "File changed"),
    Entry(
        &["files.sftpStatus"],
        "服务器未能完成此操作。",
        "The server couldn't complete this action.",
    ),
    Entry(
        &["files.busy"],
        "另一个文件操作尚未结束，请稍后重试。",
        "Another file operation is still in progress. Try again shortly.",
    ),
    Entry(
        &["files.stopping"],
        "传输正在收尾，请稍后重试。",
        "A transfer is finishing. Try again shortly.",
    ),
    Entry(
        &["files.requestEnded"],
        "无法完成操作，请刷新后重试。",
        "Couldn't complete the operation. Refresh and try again.",
    ),
    Entry(&["files.cancelled"], "已取消", "Cancelled"),
    Entry(&["files.completed"], "已完成", "Completed"),
    Entry(
        &["files.itemMissing"],
        "此项目已不存在。",
        "This item no longer exists.",
    ),
    Entry(
        &["files.fileDenied"],
        "没有访问此项目的权限。",
        "You don't have permission to access this item.",
    ),
    Entry(
        &["files.readOnly"],
        "此位置只读，无法更改文件。",
        "This location is read-only. Files can't be changed here.",
    ),
    Entry(
        &["files.notDownloaded"],
        "文件尚未下载到本机。",
        "This file hasn't been downloaded to this computer.",
    ),
    Entry(
        &["files.notDirectory"],
        "此路径不是目录。",
        "This path isn't a folder.",
    ),
    Entry(&["files.expectedFile"], "请选择文件。", "Select a file."),
    Entry(
        &["files.mountBoundary"],
        "无法删除其他磁盘上的内容。",
        "Can't delete contents on another disk.",
    ),
    Entry(
        &["files.unsupportedItem"],
        "此项目不支持此操作。",
        "This action isn't available for this item.",
    ),
    Entry(
        &["files.listRead"],
        "无法读取此目录，请刷新后重试。",
        "Couldn't read this folder. Refresh and try again.",
    ),
    Entry(
        &["files.attributesRead"],
        "无法读取此项目的属性。",
        "Couldn't read this item's properties.",
    ),
    Entry(
        &["files.localRead"],
        "无法读取本机文件。",
        "Couldn't read the local file.",
    ),
    Entry(
        &["files.localWrite"],
        "无法写入本机文件。",
        "Couldn't write to the local file.",
    ),
    Entry(
        &["files.localOpen"],
        "无法打开本机文件。",
        "Couldn't open the local file.",
    ),
    Entry(
        &["files.createFailed"],
        "无法在此目录中新建项目。",
        "Couldn't create an item in this folder.",
    ),
    Entry(
        &["files.renameFailed"],
        "无法重命名此项目。",
        "Couldn't rename this item.",
    ),
    Entry(
        &["files.deleteFailed"],
        "无法删除此项目。",
        "Couldn't delete this item.",
    ),
    Entry(
        &["files.copyFailed"],
        "无法复制此文件。",
        "Couldn't copy this file.",
    ),
    Entry(
        &["files.copyLeft"],
        "操作已完成，另有一份副本未删除：{path}",
        "Done. A copy is still at {path}",
    ),
    Entry(
        &["files.backupKept"],
        "无法确认文件是否完整。完整的副本保留在{path}，内容可能是更改前或更改后的。请检查后再删除。",
        "Couldn't confirm whether the file is complete. A complete copy, from before or after the change, was kept at {path}. Check it before you delete it.",
    ),
    Entry(
        &["files.copyGone"],
        "副本已不存在。",
        "The copy no longer exists.",
    ),
    Entry(
        &["files.connectionLost"],
        "文件传输连接已断开，请重试。",
        "The file transfer connection was lost. Try again.",
    ),
    Entry(
        &["files.remoteIo"],
        "无法与服务器交换文件数据。",
        "Couldn't exchange file data with the server.",
    ),
    Entry(
        &["files.protocol"],
        "无法识别服务器返回的文件信息。",
        "Couldn't read the file information returned by the server.",
    ),
    Entry(
        &["files.interrupted"],
        "传输已中断。",
        "Transfer interrupted.",
    ),
    Entry(
        &["files.destinationMissing"],
        "缺少原连接信息，请重新选择文件。",
        "The original connection details are missing. Select the file again.",
    ),
    Entry(
        &["files.destinationChanged"],
        "连接目标已更改，请重新选择文件。",
        "The connection destination changed. Select the file again.",
    ),
    Entry(
        &["files.sourceChanged"],
        "源文件已更改，请重新开始传输。",
        "The source file changed. Start the transfer again.",
    ),
    Entry(
        &["files.unverifiable"],
        "无法确认文件内容，请检查后重试。",
        "Couldn't verify the file contents. Check the file before retrying.",
    ),
    Entry(
        &["files.lengthMismatch"],
        "传输前后文件大小不符，请检查源文件。",
        "The file sizes don't match. Check the source file.",
    ),
    Entry(
        &["files.partial"],
        "传输中断，目标文件可能不完整。",
        "Transfer interrupted. The destination file may be incomplete.",
    ),
    Entry(
        &["files.transferOpen"],
        "无法打开要传输的文件。",
        "Couldn't open the file for transfer.",
    ),
    Entry(
        &["files.transferRead"],
        "无法读取源文件。",
        "Couldn't read the source file.",
    ),
    Entry(
        &["files.transferWrite"],
        "无法写入目标文件。",
        "Couldn't write to the destination file.",
    ),
    Entry(
        &["files.transferClose"],
        "无法确认目标文件是否写入完整。",
        "Couldn't confirm that the destination file was written in full.",
    ),
    Entry(
        &["files.recordsUnreadable"],
        "无法读取传输记录。",
        "Couldn't read the transfer history.",
    ),
    Entry(
        &["files.folderUnsaved"],
        "目录传输记录未保存。退出后可能无法继续下载。",
        "The folder transfer record was not saved. You may not be able to resume the download after quitting.",
    ),
    Entry(
        &["files.recordsUnsaved"],
        "传输进度未保存，正在重试。",
        "Transfer progress wasn't saved. Retrying.",
    ),
    Entry(
        &["files.recordsElsewhere"],
        "其他 Moke Terminal 正在保存传输记录，此处的下载退出后无法继续。",
        "Another Moke Terminal is saving the transfer history. Downloads here can't be resumed after quitting.",
    ),
    Entry(
        &["files.recordsDiscarded"],
        "部分传输记录无法恢复。",
        "Some transfer records couldn't be restored.",
    ),
    Entry(
        &["files.partialKept"],
        "无法安全删除未完成的下载，文件已保留。",
        "Couldn't safely delete the unfinished download. The file was kept.",
    ),
    Entry(
        &["files.removeFailed"],
        "无法删除本机文件，传输记录已保留。",
        "Couldn't delete the local file. The transfer record was kept.",
    ),
    Entry(
        &["files.protectedCopyFailed"],
        "无法创建带来源标记的只读副本，文件未打开。",
        "Couldn’t create a quarantined read-only copy. The file wasn’t opened.",
    ),
    Entry(
        &["files.openFailed"],
        "无法用其他应用打开此文件。",
        "Couldn't open this file in another app.",
    ),
    Entry(
        &["files.pathNotInsertable"],
        "无法将此路径安全地插入终端。",
        "Can't safely insert this path into the terminal.",
    ),
    Entry(
        &["files.inputUnavailable"],
        "当前终端无法接收输入。",
        "This terminal can't accept input right now.",
    ),
];

use moke_app::files::{Close, Content, Decision, Outcome, Question, Recovery, Task};
use moke_domain::EntryKind;
use moke_domain::files::display_name;

pub struct Prompt {
    pub title: String,
    pub message: String,
    /// Cancel is always first and has initial focus.
    pub choices: Vec<(Decision, &'static str)>,
}

fn label(zh: bool, cn: &'static str, en: &'static str) -> &'static str {
    if zh { cn } else { en }
}

pub fn prompt(question: &Question, host: &str, zh: bool) -> Prompt {
    let text = |cn, en| label(zh, cn, en);
    let host = display_name(host);
    let mut choices = vec![(Decision::Cancel, text("取消", "Cancel"))];
    let (title, message) = match question {
        Question::ReplaceDownload { name } => {
            let name = display_name(&name.to_string_lossy());
            choices.push((
                Decision::RestartDownload,
                text("重新下载", "Download Again"),
            ));
            let message = if zh {
                format!("服务器上的文件已更改，需要从头下载。下载完成后将替换「{name}」。")
            } else {
                format!(
                    "The file on the server has changed and must be downloaded from the beginning. When the download finishes, it will replace “{name}”."
                )
            };
            (text("重新下载？", "Download again?").into(), message)
        }
        Question::Restart { upload } => {
            let (code, decision, button) = if *upload {
                (
                    "files.restartUpload",
                    Decision::RestartUpload,
                    text("覆盖并重新上传", "Overwrite and upload again"),
                )
            } else {
                (
                    "files.restartDownload",
                    Decision::RestartDownload,
                    text("重新下载", "Download again"),
                )
            };
            choices.push((decision, button));
            (super::text(code, zh).unwrap().into(), String::new())
        }
        Question::Permanent { names } => {
            choices.push((Decision::Delete, text("永久删除", "Delete permanently")));
            let n = names.len();
            let folder = names.iter().any(|(_, kind)| *kind == EntryKind::Directory);
            let bin = trash_name(zh);
            if let [(name, kind)] = &names[..] {
                let name = display_name(&name.to_string_lossy());
                if *kind == EntryKind::Symlink {
                    (
                        text("删除符号链接？", "Delete symbolic link?").into(),
                        if zh {
                            format!(
                                "删除符号链接「{name}」？链接指向的内容不会删除。此操作无法撤销。"
                            )
                        } else {
                            format!(
                                "Delete the symbolic link “{name}”? Its target will be kept. This can't be undone."
                            )
                        },
                    )
                } else {
                    let contents = if folder {
                        text("及其全部内容", " and its contents")
                    } else {
                        ""
                    };
                    (
                        text("永久删除？", "Delete permanently?").into(),
                        if zh {
                            format!("无法将「{name}」{contents}移到{bin}。永久删除后无法撤销。")
                        } else {
                            format!(
                                "“{name}”{contents} can't be moved to the {bin}. Permanent deletion can't be undone."
                            )
                        },
                    )
                }
            } else if zh {
                let extra = if folder {
                    "其中的目录将连同全部内容一起删除。"
                } else {
                    ""
                };
                (
                    format!("永久删除 {n} 项？"),
                    format!("无法将所选的 {n} 项移到{bin}。{extra}永久删除后无法撤销。"),
                )
            } else {
                let extra = if folder {
                    " Folders will be deleted with all their contents."
                } else {
                    ""
                };
                (
                    format!("Permanently delete {n} items?"),
                    format!(
                        "The {n} selected items can't be moved to the {bin}.{extra} Permanent deletion can't be undone."
                    ),
                )
            }
        }
        Question::RemoteDelete { names } => {
            choices.push((Decision::Delete, text("删除", "Delete")));
            let n = names.len();
            if let [(name, kind)] = &names[..] {
                let name = display_name(&name.to_string_lossy());
                match kind {
                    EntryKind::Directory => (
                        text("删除目录？", "Delete folder?").into(),
                        if zh {
                            format!("从 {host} 删除「{name}」及其全部内容？此操作无法撤销。")
                        } else {
                            format!(
                                "Delete “{name}” and its contents from {host}? This can't be undone."
                            )
                        },
                    ),
                    EntryKind::Symlink => (
                        text("删除符号链接？", "Delete symbolic link?").into(),
                        if zh {
                            format!(
                                "从 {host} 删除符号链接「{name}」？链接指向的内容不会删除。此操作无法撤销。"
                            )
                        } else {
                            format!(
                                "Delete the symbolic link “{name}” from {host}? Its target will be kept. This can't be undone."
                            )
                        },
                    ),
                    _ => (
                        text("删除文件？", "Delete file?").into(),
                        if zh {
                            format!("从 {host} 删除「{name}」？此操作无法撤销。")
                        } else {
                            format!("Delete “{name}” from {host}? This can't be undone.")
                        },
                    ),
                }
            } else if zh {
                (
                    format!("删除 {n} 项？"),
                    format!(
                        "从 {host} 删除所选的 {n} 项？其中的目录将连同全部内容一起删除。此操作无法撤销。"
                    ),
                )
            } else {
                (
                    format!("Delete {n} items?"),
                    format!(
                        "Delete the {n} selected items from {host}, including the contents of any folders? This can't be undone."
                    ),
                )
            }
        }
        Question::Conflicts {
            folders,
            upload,
            count,
            first,
        } => {
            choices.extend([
                (Decision::Skip, text("跳过", "Skip")),
                (Decision::KeepBoth, text("保留两者", "Keep both")),
                (Decision::Overwrite, text("覆盖", "Overwrite")),
            ]);
            let list = first
                .iter()
                .take(5)
                .map(|s| display_name(&s.to_string_lossy()))
                .collect::<Vec<_>>()
                .join("\n");
            let title = if *folders {
                if zh {
                    format!("已有 {count} 个同名项目")
                } else if *count == 1 {
                    "An item with this name already exists".into()
                } else {
                    format!("{count} items already exist")
                }
            } else if zh {
                format!("已有 {count} 个同名文件")
            } else if *count == 1 {
                "A file with this name already exists".into()
            } else {
                format!("{count} files already exist")
            };
            // Preserving permissions on some Windows volumes requires an in-place write.
            let warning = if *upload {
                text(
                    "覆盖会直接写入原文件，中断可能留下不完整的文件。",
                    "Overwriting writes directly to the original file. An interruption may leave it incomplete.",
                )
            } else if cfg!(windows) {
                text(
                    "覆盖时可能直接写入原文件，中断可能留下不完整的文件。",
                    "Overwriting may write directly to the original file. An interruption may leave it incomplete.",
                )
            } else {
                text(
                    "原文件将被替换，此操作无法撤销。",
                    "The original files will be replaced. This can't be undone.",
                )
            };
            let warning = if *folders {
                let merge = text(
                    "同名目录将合并：其中的同名文件被覆盖，其余文件不动。",
                    "Folders with the same name will be merged. Files with matching names will be overwritten. Other files will be left unchanged.",
                );
                format!("{merge}\n{warning}")
            } else {
                warning.to_owned()
            };
            let body = if !upload {
                format!("{list}\n\n{warning}")
            } else {
                format!("{host}\n{list}\n\n{warning}")
            };
            (title, body)
        }
    };
    Prompt {
        title,
        message,
        choices,
    }
}

fn trash_name(zh: bool) -> &'static str {
    if zh && cfg!(target_os = "macos") {
        "废纸篓"
    } else if !zh && cfg!(windows) {
        "Recycle Bin"
    } else {
        label(zh, "回收站", "Trash")
    }
}

pub fn moved(name: &str, count: usize, zh: bool) -> String {
    let bin = trash_name(zh);
    let name = display_name(name);
    match (zh, count) {
        (true, 1) => format!("已移到{bin}：{name}"),
        (true, _) => format!("已将 {count} 项移到{bin}"),
        (false, 1) => format!("Moved “{name}” to the {bin}"),
        (false, _) => format!("Moved {count} items to the {bin}"),
    }
}

pub fn outcome(result: &Outcome, zh: bool) -> Option<String> {
    let code = result.notice()?;
    let (deleted, n) = match code {
        "files.partlyDeleted" => (true, result.removed),
        "files.partlyCopied" => (false, result.completed as u64),
        _ => return super::text(code, zh).map(str::to_owned),
    };
    let reason = super::text(result.reason()?, zh)?;
    if deleted && result.recycled > 0 {
        let moved = progress(n, result.recycled, None, zh);
        return Some(if zh {
            format!("{moved}，其余未删除：{reason}")
        } else {
            format!("{moved}. The rest weren't deleted: {reason}")
        });
    }
    let item = if n == 1 { "item" } else { "items" };
    Some(match (zh, deleted) {
        (true, true) => format!("已删除 {n} 项，其余未删除：{reason}"),
        (true, false) => format!("已复制 {n} 项，其余未复制：{reason}"),
        (false, true) => format!("Deleted {n} {item}. The rest weren't deleted: {reason}"),
        (false, false) => format!("Copied {n} {item}. The rest weren't copied: {reason}"),
    })
}

pub fn button(action: Recovery, zh: bool) -> &'static str {
    use Recovery::*;
    let (cn, en) = match action {
        ShowHidden => ("显示隐藏文件", "Show hidden files"),
        ShowCopy => ("显示副本", "Show copy"),
        ClearFilter => ("清除筛选", "Clear filter"),
        Parent => ("上级目录", "Parent folder"),
        Home => ("主目录", "Home folder"),
        Retry => ("重试", "Retry"),
        Refresh => ("刷新", "Refresh"),
        Reconnect => ("重新连接", "Reconnect"),
        ExitAnyway => ("仍要退出", "Quit anyway"),
    };
    label(zh, cn, en)
}

pub fn preview_note(content: &Content, zh: bool) -> Option<&'static str> {
    match content {
        Content::Info => Some(label(
            zh,
            "无法预览此类型的文件。",
            "This type of file can't be previewed.",
        )),
        Content::Text { offset, .. } if *offset > 0 => Some(label(
            zh,
            "仅显示末尾 512 KB",
            "Showing only the last 512 KB",
        )),
        _ => None,
    }
}

pub fn confirm_image(size: u64, zh: bool) -> (String, &'static str, &'static str) {
    let size = bytes(size);
    let title = if zh {
        format!("此图片大小为 {size}，仍要预览吗？")
    } else {
        format!("Preview this {size} image?")
    };
    (
        title,
        label(zh, "取消", "Cancel"),
        label(zh, "预览", "Preview"),
    )
}

pub(crate) fn bytes(n: u64) -> String {
    let mut size = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if size < 1000.0 || unit == "TB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{size:.1} {unit}")
            };
        }
        size /= 1000.0;
    }
    unreachable!()
}

pub fn destination(upload: bool, host: Option<&str>, path: &str, zh: bool) -> String {
    let op = if upload {
        label(zh, "上传到", "Upload to")
    } else {
        label(zh, "下载到", "Download to")
    };
    let path = display_name(path);
    match host {
        Some(host) => format!("{op} {}:{path}", display_name(host)),
        None => format!("{op} {path}"),
    }
}

pub fn transfer(task: &Task, current: bool, zh: bool) -> (String, String) {
    if let Some(p) = &task.folder {
        let number = |n: u64| {
            let mut out = n.to_string();
            let mut i = out.len();
            while i > 3 {
                i -= 3;
                out.insert(i, ',');
            }
            out
        };
        let name = display_name(&task.name);
        let count = number(p.items);
        if p.scanning {
            return (
                name,
                if zh {
                    format!("扫描中 · {count} 项")
                } else if p.items == 1 {
                    "Scanning · 1 item".into()
                } else {
                    format!("Scanning · {count} items")
                },
            );
        }
        if p.failed + p.skipped > 0
            && matches!(
                task.state,
                moke_domain::CheckpointState::Done | moke_domain::CheckpointState::Failed
            )
        {
            let mut problems = vec![];
            if p.failed > 0 {
                let n = number(p.failed);
                problems.push(if zh {
                    format!("{n} 项失败")
                } else {
                    format!("{n} failed")
                });
            }
            if p.skipped > 0 {
                let n = number(p.skipped);
                problems.push(if zh {
                    format!("{n} 项跳过")
                } else {
                    format!("{n} skipped")
                });
            }
            return (name, problems.join(if zh { "，" } else { ", " }));
        }
        let target = destination(
            task.upload,
            (!current).then_some(&task.label),
            &task.destination,
            zh,
        );
        let sent = bytes(task.done.max(0) as u64);
        let total = bytes(task.total.unwrap_or(0).max(0) as u64);
        return (
            name,
            format!(
                "{target} · {} / {count} · {sent} / {total}",
                number(p.finished)
            ),
        );
    }
    if let Some(saved) = &task.saved_as {
        let original = display_name(&moke_domain::join_remote_path(
            &task.destination,
            &task.name,
        ));
        let saved = display_name(saved);
        let detail = if zh {
            format!("未替换「{original}」，已另存为「{saved}」。")
        } else {
            format!("“{original}” was not replaced. The file was saved as “{saved}”.")
        };
        let detail = if current {
            detail
        } else {
            format!("{} · {detail}", display_name(&task.label))
        };
        return (display_name(&task.name), detail);
    }
    // A cancelled download may already have discarded its partial
    // file. Its status stands alone when there is no destination.
    if task.destination.is_empty() {
        let host = if current {
            String::new()
        } else {
            display_name(&task.label)
        };
        return (display_name(&task.name), host);
    }
    let target = destination(
        task.upload,
        (!current).then_some(&task.label),
        &task.destination,
        zh,
    );
    let mut progress = bytes(task.done.max(0) as u64);
    if let Some(total) = task.total.filter(|n| *n >= 0) {
        progress += &format!(" / {}", bytes(total as u64));
    }
    (display_name(&task.name), format!("{target} · {progress}"))
}

pub fn progress(removed: u64, recycled: usize, copied: Option<u64>, zh: bool) -> String {
    if let Some(n) = copied {
        return bytes(n);
    }
    let deleted = removed.saturating_sub(recycled as u64);
    let mut parts = Vec::new();
    if recycled > 0 {
        let bin = trash_name(zh);
        parts.push(if zh {
            format!("已将 {recycled} 项移到{bin}")
        } else {
            let noun = if recycled == 1 { "item" } else { "items" };
            format!("Moved {recycled} {noun} to the {bin}")
        });
    }
    if deleted > 0 || recycled == 0 {
        parts.push(if zh {
            format!("已删除 {deleted} 项")
        } else if deleted == 1 {
            "Deleted 1 item".into()
        } else {
            format!("Deleted {deleted} items")
        });
    }
    parts.join(if zh { "，" } else { ". " })
}

pub fn summary(count: usize, active: bool, zh: bool) -> String {
    match (zh, active) {
        (true, true) => format!("正在传输 {count} 项"),
        (true, false) => format!("传输 · {count} 项"),
        (false, true) if count == 1 => "Transferring 1 file".into(),
        (false, true) => format!("Transferring {count} files"),
        (false, false) => format!("Transfers · {count}"),
    }
}

#[cfg(any(unix, windows))]
pub(crate) fn saved_beside(
    original: &std::path::Path,
    saved: &std::path::Path,
    zh: bool,
) -> String {
    let name =
        |p: &std::path::Path| display_name(&p.file_name().unwrap_or_default().to_string_lossy());
    let (old, new) = (name(original), name(saved));
    if zh {
        format!("无法替换「{old}」，已另存为「{new}」。")
    } else {
        format!("Couldn’t replace “{old}”. The file was saved as “{new}”.")
    }
}

#[cfg(any(unix, windows))]
pub(crate) fn publish_failed(path: &std::path::Path, zh: bool) -> String {
    let path = display_name(&path.to_string_lossy());
    if zh {
        format!("无法保存下载的文件。请检查临时文件「{path}」。")
    } else {
        format!("Couldn’t save the download. Check the temporary file at “{path}”.")
    }
}

/// `path` is that of the first of them.
#[cfg(any(unix, windows))]
pub(crate) fn partial_kept(path: &std::path::Path, count: usize, zh: bool) -> String {
    let path = display_name(&path.to_string_lossy());
    match (zh, count) {
        (true, 1) => format!("无法安全删除未完成的下载，文件已保留。请检查「{path}」。"),
        (true, n) => {
            format!("无法安全删除 {n} 个未完成的下载，文件已保留。请检查「{path}」等文件。")
        }
        (false, 1) => format!(
            "Couldn’t safely delete the unfinished download. The file was kept. Check “{path}”."
        ),
        (false, n) => format!(
            "Couldn’t safely delete {n} unfinished downloads. The files were kept. Check “{path}” and the others."
        ),
    }
}

#[cfg(any(unix, windows))]
pub(crate) fn stage_failed(path: &std::path::Path, zh: bool) -> String {
    let path = display_name(&path.to_string_lossy());
    if zh {
        format!("未能删除临时文件。请检查「{path}」。")
    } else {
        format!("Couldn’t remove the temporary file. Check “{path}”.")
    }
}

pub fn closing(close: &Close, zh: bool) -> Option<String> {
    let n = close.count();
    if n == 0 {
        return None;
    }
    if zh {
        let effect = if close.exiting() {
            "退出后中断。下载可稍后继续，上传需要重新开始。"
        } else {
            "关闭后中断，可稍后继续。"
        };
        return Some(format!("正在传输 {n} 个文件，{effect}"));
    }
    let ongoing = if n == 1 {
        "One file is being transferred.".into()
    } else {
        format!("{n} files are being transferred.")
    };
    let effect = if close.exiting() {
        "Quitting interrupts transfers. Downloads can resume later. Uploads must start over."
    } else {
        "Closing interrupts transfers. You can resume them later."
    };
    Some(format!("{ongoing} {effect}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_link_prompt_distinguishes_the_target_and_keeps_cancel_first() {
        let q = Question::RemoteDelete {
            names: vec![(std::ffi::OsStr::new("current").into(), EntryKind::Symlink)],
        };
        for zh in [true, false] {
            let p = prompt(&q, "server", zh);
            assert!(p.message.contains("server") && p.message.contains("current"));
            assert!(
                p.message
                    .contains(if zh { "不会删除" } else { "will be kept" })
            );
            assert_eq!(p.choices[0].0, Decision::Cancel);
        }
    }
    #[test]
    fn file_requests_share_connection_errors_without_exposing_diagnostics() {
        use moke_app::files::{Context, remote_error};
        use moke_kernel::files::FileError;
        use moke_ssh::{IoKind, SshError as S};
        let connect =
            |error| remote_error(Context::List, &FileError::Connect { error, dial: None });
        for (error, common) in [
            (S::HostKeyRejected, "refused"),
            (S::AuthFailed, "auth"),
            (S::AuthInput, "authInput"),
            (S::NoSftp, "upload.noSftp"),
            (
                S::Io {
                    kind: IoKind::Timeout,
                },
                "connectTimeout",
            ),
            (
                S::Dial {
                    code: "LOGIN_EXPIRED".into(),
                },
                "LOGIN_EXPIRED",
            ),
            (
                S::Dial {
                    code: "unrecognized detail".into(),
                },
                "INTERNAL",
            ),
        ] {
            let code = connect(error);
            for zh in [false, true] {
                assert_eq!(
                    super::super::text(code, zh).unwrap(),
                    super::super::text(common, zh).unwrap()
                );
            }
        }
        let request = FileError::operation(S::Io {
            kind: IoKind::Timeout,
        });
        assert_eq!(remote_error(Context::Read, &request), "connectTimeout");
    }

    #[test]
    fn confirmations_show_the_effect_and_escape_unsafe_names() {
        let q = Question::Conflicts {
            folders: false,
            upload: true,
            count: 1,
            first: vec![std::ffi::OsStr::new("x\ny\u{202e}").into()],
        };
        let shown = prompt(&q, "server", true);
        assert!(shown.message.contains(r"x\ny\u{202e}") && !shown.message.contains('\u{202e}'));
        assert_eq!(shown.choices.len(), 4);
        let up = prompt(&Question::Restart { upload: true }, "host", true);
        assert!(up.title.contains("覆盖"));
        assert_eq!(up.choices[1], (Decision::RestartUpload, "覆盖并重新上传"));
        assert!(
            prompt(&Question::Restart { upload: false }, "host", true)
                .title
                .contains("现有文件会保留")
        );
        let q = Question::Permanent {
            names: vec![(std::ffi::OsStr::new("d").into(), EntryKind::Directory)],
        };
        assert!(prompt(&q, "", true).message.contains("及其全部内容"));
        let partial = Outcome {
            removed: 1,
            error: Some("files.itemChanged"),
            ..Outcome::default()
        };
        assert!(
            outcome(&partial, false)
                .unwrap()
                .starts_with("Deleted 1 item.")
        );
        assert!(!outcome(&partial, true).unwrap().contains("未做任何更改"));
    }

    #[test]
    fn a_stopped_batch_distinguishes_trash_from_permanent_removals() {
        let mut result = Outcome {
            removed: 2,
            recycled: 2,
            error: Some("files.fileDenied"),
            ..Outcome::default()
        };
        for zh in [true, false] {
            let text = outcome(&result, zh).unwrap();
            assert!(text.starts_with(&moved("", 2, zh)));
            assert!(!text.contains(if zh { "已删除" } else { "Deleted" }));
            assert!(text.ends_with(super::super::text("files.fileDenied", zh).unwrap()));
        }
        result.removed += 1;
        assert!(outcome(&result, true).unwrap().contains("已删除 1 项"));
        assert!(outcome(&result, false).unwrap().contains("Deleted 1 item."));
    }

    #[test]
    fn each_panel_message_resolves_in_both_languages() {
        let mut keys = std::collections::HashSet::new();
        for Entry(names, zh, en) in TEXTS {
            for name in *names {
                assert!(keys.insert(*name));
                assert_ne!(zh, en);
                assert_eq!(super::super::text(name, true), Some(*zh));
                assert_eq!(super::super::text(name, false), Some(*en));
            }
        }
    }
}
