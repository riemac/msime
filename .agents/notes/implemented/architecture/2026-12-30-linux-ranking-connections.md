# Agent Note: Linux 选词调频复用主词库连接

Status: implemented

## Problem

[首选词调频](../bug-fix/2026-11-28-default-pick-promoted-above-shorter-code.md)在提交路径上读取主词库。反复打开带有大量表和索引的 SQLite 文件会增加选词耗时。个人学习日志已有自己的缓存，主词库仍会重复打开。

## Decision

在 Linux 研究分支中，调频查询和更新各保留一个空闲连接。借出时核对线程、路径、设备号、文件身份及权限。退出事务前不会归还连接。关闭缓存时推进代次，旧借用即使稍后归还也不能回到池中。保留已有的路径校验和 SQLite 事务语义。释放时机参考[会话与学习日志的生命周期](2026-10-29-core-session-lifecycle-and-journal-threads.md)。

## Alternatives considered

关掉学习可以降低一部分耗时，但会失去个人词频调整。将工作词库改成 WAL 能减少部分同步写盘，但在交替测量中没有稳定降低慢请求耗时。两种做法均未采用。

## Consequences

重复选词可省去重新打开词库的开销，代价是多保留至多两个空闲连接。写入和生词学习仍会占用输入线程。缓存目前使用 Unix 文件元数据，面向 Linux 构建。验证涵盖文件替换、事务中断、符号链接拒绝、跨线程关闭，以及原版和研究版轮流读取同一份合成学习记录。
