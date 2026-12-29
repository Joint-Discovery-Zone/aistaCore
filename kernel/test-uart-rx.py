#!/usr/bin/env python3
"""Feed the emulated 16550 over a serial socket, not through a guest syscall."""
import argparse
import os
import socket
import subprocess
import sys
import tempfile
import time


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--kernel", required=True)
    parser.add_argument("--smp", required=True)
    parser.add_argument("--log", required=True)
    parser.add_argument("--timeout", type=float, default=20.0)
    args = parser.parse_args()
    payload = b"uart-rx:ping\n"
    deadline = time.monotonic() + args.timeout
    qemu = None
    received = bytearray()
    error = None
    with tempfile.TemporaryDirectory(prefix="aista-rx-") as temp:
        use_tcp = (os.name == "nt") or not hasattr(socket, "AF_UNIX")
        if use_tcp:
            # Find a free loopback TCP port for Windows QEMU serial chardev.
            probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
            probe.close()
            chardev = f"socket,id=uart0,host=127.0.0.1,port={port},server=on,wait=off"
        else:
            serial_path = os.path.join(temp, "serial.sock")
            chardev = f"socket,id=uart0,path={serial_path},server=on,wait=off"
        qemu = subprocess.Popen(
            [
                os.environ.get("QEMU", "qemu-system-riscv64"),
                "-machine", "virt", "-bios", "default", "-m", "128M",
                "-smp", args.smp, "-display", "none", "-monitor", "none",
                "-chardev", chardev,
                "-serial", "chardev:uart0", "-kernel", args.kernel,
            ],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        sock = None
        try:
            while time.monotonic() < deadline:
                if qemu.poll() is not None:
                    raise RuntimeError(f"QEMU exited before the RX test ({qemu.returncode})")
                if use_tcp:
                    try:
                        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                        sock.settimeout(0.2)
                        sock.connect(("127.0.0.1", port))
                        break
                    except OSError:
                        if sock is not None:
                            sock.close()
                        sock = None
                elif os.path.exists(serial_path):
                    try:
                        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                        sock.settimeout(0.2)
                        sock.connect(serial_path)
                        break
                    except OSError:
                        if sock is not None:
                            sock.close()
                        sock = None
                time.sleep(0.02)
            if sock is None:
                raise TimeoutError("serial socket did not become ready")
            sent = False
            while time.monotonic() < deadline:
                try:
                    chunk = sock.recv(4096)
                    if not chunk:
                        break
                    received.extend(chunk)
                except socket.timeout:
                    pass
                except ConnectionResetError:
                    break
                if not sent and b"aista: uart-rx-ready\n" in received:
                    # Let the driver finish its readiness write and enter wait.
                    time.sleep(0.2)
                    sock.sendall(payload)
                    sent = True
                if sent and b"aista: uart-rx-ok\n" in received and qemu.poll() is not None:
                    break
            else:
                raise TimeoutError(f"UART RX marker missing; sent={sent}")
            if not sent:
                raise RuntimeError("serial stream ended before RX driver was ready")
            if qemu.poll() is None and b"init: all checks passed" in received:
                # QEMU's socket chardev can stay alive while its peer is open
                # after guest shutdown; the test has already observed DONE.
                sock.close()
                sock = None
                qemu.wait(timeout=3)
            echo = b"aista: uart-rx-ready\n" + payload + b"aista: uart-rx-ok\n"
            if echo not in received:
                raise RuntimeError("echoed host payload was not observed on serial")
            if b"AISTA_DONE " not in received or b"init: all checks passed" not in received:
                raise RuntimeError("guest did not finish the suite after RX echo")
            if qemu.returncode != 0:
                raise RuntimeError(f"QEMU exit status {qemu.returncode}")
            if b"init: FAILED" in received or b"KERNEL PANIC" in received:
                raise RuntimeError("guest reported a failure")
        except Exception as exc:
            error = str(exc)
        finally:
            if sock is not None:
                sock.close()
            if qemu is not None and qemu.poll() is None:
                qemu.kill()
                qemu.wait()
    if qemu is not None and qemu.poll() is None:
        qemu.wait()
    # Reading remaining stderr after process exit avoids a pipe-buffer stall.
    stderr = qemu.stderr.read().decode("utf-8", "replace") if qemu and qemu.stderr else ""
    os.makedirs(os.path.dirname(args.log), exist_ok=True)
    with open(args.log, "wb") as stream:
        stream.write(received)
    if error:
        print(f"FAIL uart-rx -smp {args.smp}: {error}", file=sys.stderr)
        if stderr.strip():
            print(stderr, file=sys.stderr)
        return 1
    print(f"UART_RX_OK smp={args.smp} payload={payload!r} delegated_irq=10")
    return 0


if __name__ == "__main__":
    sys.exit(main())
