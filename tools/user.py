#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
from deepseek
"""
"""
在伪终端(pty)中执行 `make build && make judge`：
- 保持完整 tty 语义，方向键等交互正常；
- 实时透传输出到当前终端；
- 同时用正则匹配 `[JUDGE] 运行记录保存在 .../launch-<数字>`；
- 结束后询问 `which test :`，若为正整数，把 launch 目录复制到 result/test_<N>/ 下。
"""

import os
import pty
import re
import select
import shutil
import sys
import termios
import tty

PATTERN = re.compile(
    r"\[JUDGE\]\s*运行记录保存在\s*(?P<path>/\S*?/launch-(?P<num>\d+))"
)

CMD = "make build && make judge"


def run_in_pty(cmd: str):
    """在 pty 中运行命令，透传 IO，同时返回所有输出文本。"""
    master_fd, slave_fd = pty.openpty()

    # 让子进程的 stdin/stdout/stderr 都指向 slave pty
    pid = os.fork()
    if pid == 0:
        # 子进程
        os.close(master_fd)
        os.setsid()
        # 设置 slave 为控制终端
        try:
            import fcntl
            fcntl.ioctl(slave_fd, termios.TIOCSCTTY, 0)
        except Exception:
            pass
        os.dup2(slave_fd, 0)
        os.dup2(slave_fd, 1)
        os.dup2(slave_fd, 2)
        if slave_fd > 2:
            os.close(slave_fd)
        os.execvp("/bin/sh", ["/bin/sh", "-c", cmd])
        os._exit(127)

    # 父进程
    os.close(slave_fd)

    # 保存终端原始设置，进入 raw 模式以便按键（含方向键）直接透传
    stdin_fd = sys.stdin.fileno()
    stdout_fd = sys.stdout.fileno()
    old_tty = None
    try:
        old_tty = termios.tcgetattr(stdin_fd)
        tty.setraw(stdin_fd)
    except Exception:
        old_tty = None

    buf = bytearray()
    collected = []  # 用于最终正则匹配（去掉 ANSI 控制符后更稳）

    try:
        while True:
            rlist = [master_fd]
            if old_tty is not None:
                rlist.append(stdin_fd)
            try:
                r, _, _ = select.select(rlist, [], [], 0.1)
            except InterruptedError:
                continue

            if master_fd in r:
                try:
                    data = os.read(master_fd, 4096)
                except OSError:
                    data = b""
                if not data:
                    break
                # 透传到终端
                os.write(stdout_fd, data)
                # 累积到缓冲区（按行切分做匹配，避免跨块）
                buf.extend(data)
                while b"\n" in buf:
                    line, _, rest = buf.partition(b"\n")
                    buf = bytearray(rest)
                    collected.append(line.decode("utf-8", "replace"))

            if old_tty is not None and stdin_fd in r:
                try:
                    data = os.read(stdin_fd, 1024)
                except OSError:
                    data = b""
                if data:
                    os.write(master_fd, data)

        # 处理剩余不足一行的缓冲
        if buf:
            collected.append(buf.decode("utf-8", "replace"))
    finally:
        # 恢复终端
        if old_tty is not None:
            try:
                termios.tcsetattr(stdin_fd, termios.TCSADRAIN, old_tty)
            except Exception:
                pass

    # 关闭 master 并回收子进程
    try:
        os.close(master_fd)
    except OSError:
        pass

    try:
        _, status = os.waitpid(pid, 0)
    except ChildProcessError:
        status = 0

    return "\n".join(collected), status


def strip_ansi(s: str) -> str:
    """去掉 ANSI 转义，避免干扰正则。"""
    return re.sub(r"\x1b\[[0-9;?]*[ -/]*[@-~]", "", s)


def main():
    output, status = run_in_pty(CMD)

    if status != 0:
        print(f"\n[WARN] 命令退出码 = {status}")

    # 匹配最后一条运行记录路径
    clean = strip_ansi(output)
    matches = list(PATTERN.finditer(clean))
    if not matches:
        print("[ERROR] 未匹配到运行记录保存路径")
        return

    src = matches[-1].group("path")
    if not os.path.isdir(src):
        print(f"[ERROR] 源目录不存在: {src}")
        return

    # 询问用户
    try:
        ans = input("which test : ")
    except (EOFError, KeyboardInterrupt):
        print("\n[INFO] 用户取消")
        return

    try:
        n = int(ans.strip())
    except ValueError:
        print(f"[ERROR] 无效输入: {ans!r}")
        return

    if n <= 0:
        print("[INFO] 输入非正数，直接返回")
        return

    launch_name = os.path.basename(src.rstrip("/"))
    dst_dir = os.path.join("result", f"test_{n}")
    os.makedirs(dst_dir, exist_ok=True)
    dst = os.path.join(dst_dir, launch_name)

    if os.path.exists(dst):
        shutil.rmtree(dst)
    shutil.copytree(src, dst)
    print(f"[INFO] 已保存: {dst}")


if __name__ == "__main__":
    main()