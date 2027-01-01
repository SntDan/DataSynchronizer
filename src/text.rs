#[derive(Clone, Copy, Default)]
pub struct Lang(pub bool);
impl Lang {
    pub fn get(self, key: &str) -> &'static str {
        let (en, zh) = match key {
            "title" => ("DataSynchronizer", "DataSynchronizer"),
            "group_label" => ("Group {}", "第{}组"),
            "source_placeholder" => ("Source file or directory", "源文件或目录"),
            "target_placeholder" => ("Target file or directory", "目标文件或目录"),
            "change_btn" => ("Choose", "选择"),
            "choose_folder" => ("Select Folder", "选择文件夹"),
            "choose_file" => ("Select File", "选择文件"),
            "choose_target_file" => ("Select or Create File", "选择或新建文件"),
            "add_group_btn" => ("Add Grp", "添加组"),
            "remove_group_btn" => ("Del Grp", "删除组"),
            "mirror_chk" => ("Remove extras", "删除多余文件"),
            "settings_btn" => ("Settings", "设置"),
            "save_pairs" => ("Save Groups", "保存组"),
            "pairs_saved" => ("Directory pairs saved", "目录对已保存"),
            "settings_apply" => ("Apply", "应用"),
            "settings_cancel" => ("Cancel", "取消"),
            "settings_error" => ("Could not save settings:\n{}", "无法保存设置：\n{}"),
            "verify_chk" => ("Verify contents (xxHash)", "内容校验（xxHash）"),
            "verify_tip" => (
                "On: read and compare both files. Off: scan quickly using sizes, timestamps and snapshots.",
                "开启：读取两端文件并比较内容。关闭：按大小、时间和快照快速扫描。",
            ),
            "scan_btn" => ("1. Scan", "1. 扫描差异"),
            "sync_btn" => ("2. Sync", "2. 开始同步"),
            "stop_btn" => ("Stop", "停止"),
            "ready" => ("Ready", "就绪"),
            "scanning" => ("Scanning pair {} / {}", "正在扫描第 {} / {} 组"),
            "stopping" => ("Stopping scan…", "正在停止扫描……"),
            "scan_stopped" => ("Scan stopped", "扫描已停止"),
            "scan_done" => (
                "Scan complete  New: {}, Modified: {}, Extra: {}, Ignored: {}, Read-only kept: {}",
                "扫描完成  新增: {}，修改: {}，多余: {}，忽略: {}，只读保留: {}",
            ),
            "hash_check" => ("Verifying pair {} / {}: {}", "正在校验第 {} / {} 组：{}"),
            "sync_read_only" => (
                "\nRead-only extra files: {}; preserved without deletion.",
                "\n只读多余文件: {} 项，将保留，不删除。",
            ),
            "scan_prog" => (
                "Scanning pair {} / {}, checked {} files",
                "正在扫描第 {} / {} 组，已检查 {} 个文件",
            ),
            "start_sync" => ("Preparing to synchronize", "准备开始同步"),
            "sync_prog" => ("Synchronizing: {} / {}", "正在同步: {} / {}"),
            "sync_done" => ("Synchronization complete", "同步完成"),
            "sync_done_msg" => (
                "All path pairs have been synchronized.",
                "所有路径组均已同步完成。",
            ),
            "sync_confirm_title" => ("Confirm Synchronization", "确认同步"),
            "sync_confirm_msg" => (
                "Synchronize {} path pairs?\n\n- New files: {}\n- Modified files: {}\n",
                "即将同步 {} 组路径，请确认：\n\n- 新增文件: {}\n- 替换文件: {}\n",
            ),
            "sync_confirm_mirror" => (
                "- Extra files to delete: {}\n- Extra folders to delete: {}",
                "- 删除多余文件: {}\n- 删除多余文件夹: {}",
            ),
            "sync_confirm_no_mirror" => (
                "\nNote: {} extra target items will not be deleted.",
                "\n注意：目标中 {} 个多余项目不会被删除。",
            ),
            "warn_title" => ("Warning", "警告"),
            "warn_empty" => (
                "Please specify at least one source and target path pair.",
                "请至少设置一组源路径和目标路径。",
            ),
            "warn_source" => (
                "Source file or directory does not exist:\n{}",
                "源文件或目录不存在：\n{}",
            ),
            "warn_overlap" => (
                "Source and target in pair {} cannot contain one another.",
                "第 {} 组的源路径和目标路径不能互相包含。",
            ),
            "warn_pair_overlap" => (
                "Pairs {} and {} conflict. Targets must not overlap or cover another pair's source.",
                "第 {} 组和第 {} 组的路径冲突，请避免目标重叠或覆盖其他组的源路径。",
            ),
            "warn_dir_to_file" => (
                "Pair {} cannot synchronize a source directory to one file.",
                "第 {} 组不能把源目录同步到单个目标文件。",
            ),
            "warn_same" => (
                "Source and target in pair {} cannot be the same.",
                "第 {} 组的源目录和目标目录不能相同。",
            ),
            "warn_same_file" => (
                "The target in pair {} cannot resolve to the source file itself.",
                "第 {} 组的目标不能指向源文件本身。",
            ),
            "scan_error" => ("Scan failed:\n{}", "扫描失败：\n{}"),
            "done_title" => ("Success", "成功"),
            "browse_src" => ("Select Source Directory", "选择源目录"),
            "browse_src_file" => ("Select Source File", "选择源文件"),
            "browse_dst" => ("Select Target Directory", "选择目标目录"),
            "browse_dst_file" => ("Select or Create Target File", "选择或新建目标文件"),
            "busy_close_title" => ("Confirm Close", "确认关闭"),
            "busy_close" => (
                "A task is running. Stop and close?",
                "有任务正在运行，是否停止并关闭？",
            ),
            "sync_failed" => (
                "Synchronization incomplete: {} failed",
                "同步未完成，失败 {} 项",
            ),
            "sync_failed_msg" => ("{} items failed:\n{}", "{} 个项目处理失败：\n{}"),
            "open_file" => ("Open File", "打开文件"),
            "open_folder" => ("Open Folder", "打开文件夹"),
            "open_location" => ("Open File Location", "打开文件所在位置"),
            "ignore_item" => ("Ignore in This Pair", "仅在当前路径组忽略"),
            "ignore_global" => ("Ignore Globally (Hide)", "全局忽略（不显示）"),
            "ignore_error" => (
                "Could not read or save ignore rules:\n{}",
                "无法读取或保存忽略规则：\n{}",
            ),
            "open_error" => ("Could not open path:\n{}", "无法打开路径：\n{}"),
            _ => unreachable!("unknown translation {key}"),
        };
        if self.0 { zh } else { en }
    }
}
