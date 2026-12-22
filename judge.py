#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
在伪终端(pty)中执行 `make build && make judge`，也可选择 `make run`：
- 默认 judge；启动时可输入 run 选择 make run，或用命令行参数 run / judge；
- 保持完整 tty 语义，方向键等交互正常；
- 实时透传输出到当前终端；
- judge 匹配 `[JUDGE] 运行记录保存在 .../launch-<数字>`，
  run 匹配 `原始输出：.../launch-<数字>/uart.log`，最后兜底取 build 下最新的 launch-*；
- 结束后询问 `which test :`，若为正整数，把 launch 目录复制到 result/test_<N>/ 下；
- 在 result/test_<N>/note 中追加记录 `launch-<数字> - part <序号>`，
  序号按已有记录递增；若同一 launch id 已存在则报错且不覆盖。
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
PATTERN_RUN = re.compile(
    r"原始输出：\s*(?P<path>/\S*?/launch-(?P<num>\d+))/uart\.log"
)
DEFAULT_MODE = "judge"


def run_in_pty(cmd: str):
    """在 pty 中运行命令，透传 IO，同时返回所有输出文本。"""
    master_fd, slave_fd = pty.openpty()

    pid = os.fork()
    if pid == 0:
        os.close(master_fd)
        os.setsid()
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

    os.close(slave_fd)

    stdin_fd = sys.stdin.fileno()
    stdout_fd = sys.stdout.fileno()
    old_tty = None
    try:
        old_tty = termios.tcgetattr(stdin_fd)
        tty.setraw(stdin_fd)
    except Exception:
        old_tty = None

    buf = bytearray()
    collected = []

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
                os.write(stdout_fd, data)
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

        if buf:
            collected.append(buf.decode("utf-8", "replace"))
    finally:
        if old_tty is not None:
            try:
                termios.tcsetattr(stdin_fd, termios.TCSADRAIN, old_tty)
            except Exception:
                pass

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
    return re.sub(r"\x1b\[[0-9;?]*[ -/]*[@-~]", "", s)


def update_note(test_dir: str, launch_name: str):
    """
    在 test_dir/note 中追加/更新记录。
    规则：
      - 若 note 中已存在同一 launch id，报错且不覆盖，返回 False。
      - 否则追加 `launch-<id> - part <n>`，n 从 1 递增。
    """
    note_path = os.path.join(test_dir, "note")
    launch_id = launch_name  # 完整形如 launch-1797...

    existing_lines = []
    if os.path.isfile(note_path):
        with open(note_path, "r", encoding="utf-8") as f:
            existing_lines = f.read().splitlines()

    # 检查是否已有相同 launch id（按整条记录的首字段比对）
    for line in existing_lines:
        m = re.match(r"^\s*(\S+)\s*-\s*part\s+(\d+)\s*$", line)
        if m and m.group(1) == launch_id:
            print(
                f"[ERROR] note 中已存在相同 launch id: {launch_id}，"
                f"不覆盖（{note_path}）"
            )
            return False

    # 计算新 part 序号
    max_part = 0
    for line in existing_lines:
        m = re.match(r"^\s*(\S+)\s*-\s*part\s+(\d+)\s*$", line)
        if m:
            try:
                max_part = max(max_part, int(m.group(2)))
            except ValueError:
                pass

    new_line = f"{launch_id} - part {max_part + 1}"
    existing_lines.append(new_line)

    os.makedirs(test_dir, exist_ok=True)
    with open(note_path, "w", encoding="utf-8") as f:
        f.write("\n".join(existing_lines) + "\n")

    print(f"[INFO] note 已更新: {note_path} -> {new_line}")
    return True


def choose_mode() -> str:
    if len(sys.argv) > 1:
        mode = sys.argv[1].strip().lower()
        if mode in ("judge", "run"):
            return mode
        print(f"[ERROR] 未知模式: {sys.argv[1]!r}（可选 judge / run）")
        raise SystemExit(2)

    if sys.stdin.isatty():
        try:
            ans = input("mode [judge/run] (默认 judge): ").strip().lower()
        except (EOFError, KeyboardInterrupt):
            print("\n[INFO] 用户取消")
            raise SystemExit(0)
        if not ans:
            return DEFAULT_MODE
        if ans in ("judge", "run"):
            return ans
        print(f"[ERROR] 无效输入: {ans!r}")
        raise SystemExit(2)

    return DEFAULT_MODE


def find_launch_dir(clean: str):
    """优先匹配 judge 输出，其次匹配 run 的原始输出，最后取 build 下最新 launch-*。"""
    for pat in (PATTERN, PATTERN_RUN):
        matches = list(pat.finditer(clean))
        if matches:
            return matches[-1].group("path")

    build_dir = os.path.join(os.getcwd(), "build")
    if os.path.isdir(build_dir):
        candidates = [
            os.path.join(build_dir, d)
            for d in os.listdir(build_dir)
            if d.startswith("launch-")
        ]
        candidates = [p for p in candidates if os.path.isdir(p)]
        if candidates:
            return max(candidates, key=os.path.getmtime)
    return None


def main():
    mode = choose_mode()
    cmd = f"make build && make {mode}"

    output, status = run_in_pty(cmd)

    if status != 0:
        print(f"\n[WARN] 命令退出码 = {status}")

    clean = strip_ansi(output)
    src = find_launch_dir(clean)
    if not src:
        print("[ERROR] 未找到运行记录目录")
        return
    if not os.path.isdir(src):
        print(f"[ERROR] 源目录不存在: {src}")
        return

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

    # 先更新 note 检查冲突，再复制目录（避免重复 id 时覆盖目录）
    if not update_note(dst_dir, launch_name):
        return

    if os.path.exists(dst):
        shutil.rmtree(dst)
    shutil.copytree(src, dst)
    print(f"[INFO] 已保存: {dst}")


if __name__ == "__main__":
    main()