# 更新记录

## [v0.5.7](https://github.com/thelight02/lol-record/releases/tag/v0.5.7)

- 更新 [README](README.md) 和软件「关于」中的使用说明，细化开启全场录制、选择录像目录、导出和查看集锦的步骤，并补充常见问题。本次不改变软件功能。

## [v0.5.6](https://github.com/thelight02/lol-record/releases/tag/v0.5.6)

- 首次启动时自动打开「关于」，显示登录要求和录像文件夹设置步骤。说明成功显示后，下次启动不再自动弹出。
- 页脚的「关于」改为 ⓘ 图标，可随时点击重读说明；版本号与两个图标垂直居中对齐。

## [v0.5.5](https://github.com/thelight02/lol-record/releases/tag/v0.5.5)

- 新增「关于」，可在软件内离线阅读本版[使用说明](README.md)，其中重点提示：从查看对局到导出完成，英雄联盟客户端必须保持登录录像所属账号。
- 页脚改用低调的版本号和 GitHub 图标，保留新版本红点及最新发布页入口。

## [v0.5.4](https://github.com/thelight02/lol-record/releases/tag/v0.5.4)

- 窗口底部显示当前版本和 GitHub 项目主页链接。有新正式版时，版本号右上角显示红点；点击版本号即可在默认浏览器中打开最新 Release。
- 下载页同时提供免安装版和安装版；[使用说明](README.md) 新增英雄时刻存储路径指引和管理员权限说明。

## [v0.5.3](https://github.com/thelight02/lol-record/releases/tag/v0.5.3)

本次将本地 v0.5.x 的重构发布到 GitHub。[与上一个公开版本 v0.4.1 对比](https://github.com/thelight02/lol-record/compare/v0.4.1...v0.5.3)：

- **从录像目录查看对局**：首次使用手动选择目录，只列出已登录账号的录像、英雄、胜负、K/D/A 和时长。旧的播放器、时间线分析窗口和偏移调节已移除。
- **一键导出本人的击杀和助攻**：按游戏时间剪辑，相邻交战合并，最后一波保留前 20 秒；输出保留游戏原声的 MP4，不需要 FFmpeg。
- **补查较早对局**：战绩列表重复返回最近 20 场时，可按英雄时刻留下的对局 ID 查询。无法核实归属或事件时间时不会生成集锦。
- **管理导出文件**：可打开视频、打开所在目录或确认删除该份集锦，原录像保持不变。

此版本的安装与目录迁移说明见 [v0.5.3 使用说明](https://github.com/thelight02/lol-record/blob/v0.5.3/README.md#安装与升级)。
