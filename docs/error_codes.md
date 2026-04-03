# Error Codes

- FFMPEG_NOT_FOUND: ffmpeg.exe 不存在或不可执行
- FFMPEG_EXTRACT_FAILED: 音频提取失败
- FFMPEG_TIMEOUT: 提取超时
- WHISPER_NOT_FOUND: whisper-cli.exe 不存在
- WHISPER_ASR_FAILED: 转写进程非零退出
- WHISPER_TIMEOUT: 转写超时
- WHISPER_PARSE_ERROR: JSON 输出解析失败
- MODEL_NOT_FOUND: 模型文件不存在
- MODEL_CORRUPT: sha256 校验失败
- WORD_LIB_INVALID: 词库 schema 校验失败
- WORD_LIB_UNAVAILABLE: 共享盘和本地缓存均不可达
- DB_WRITE_FAILED: 数据库写入失败
- EXPORT_FAILED: Excel 导出失败
- FILE_UNSUPPORTED: 不支持的文件格式
- FILE_CORRUPT: 文件损坏或无法读取
