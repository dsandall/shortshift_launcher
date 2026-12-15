#!/usr/bin/env python3
"""Hazard3 RISC-V MCU test — verify firmware execution via UART output.

Identical protocol to examples/riscv-otter/test.py (same firmware, same MMIO
UART), so the two examples are directly comparable on hardware.
"""

from __future__ import annotations

import glob
import time

import serial
import serial.tools.list_ports
from serial.tools.list_ports_common import ListPortInfo

from mega_tester import PinReader, log, main



def find_basys3_uart() -> str:
    """Find the Basys 3 UART serial port (FTDI channel B)."""
    digilent_ports: list[ListPortInfo] = []
    for port_info in serial.tools.list_ports.comports():
        desc: str = (port_info.description or '').lower()
        hwid: str = (port_info.hwid or '').lower()
        if 'digilent' in desc or '0403:6010' in hwid:
            digilent_ports.append(port_info)
    for port_info in digilent_ports:
        loc: str = port_info.location or ''
        if loc.endswith('1.1') or ':1.1' in loc:
            return port_info.device
    if digilent_ports:
        return sorted(digilent_ports, key=lambda p: p.device)[-1].device
    usb_ports = sorted(glob.glob('/dev/ttyUSB*'))
    if len(usb_ports) >= 2:
        return usb_ports[1]
    if usb_ports:
        return usb_ports[0]
    raise FileNotFoundError("No Basys 3 UART port found")


def test(reader: PinReader) -> tuple[bool, str]:
    """Verify the Hazard3 RISC-V MCU via UART test output."""
    timeout = 10.0
    uart_port = find_basys3_uart()
    log(f"basys3 uart: {uart_port}")

    reader.assert_reset()
    time.sleep(0.1)

    ser = serial.Serial(uart_port, 115200, timeout=1)
    ser.reset_input_buffer()

    reader.release_reset()

    results: dict[int, str] = {}
    done = False
    start = time.monotonic()

    try:
        while time.monotonic() - start < timeout:
            line = ser.readline().decode('ascii', errors='replace').strip()
            if not line:
                continue
            if line == 'DONE':
                done = True
                break
            elif len(line) >= 2 and line[0] in ('P', 'F'):
                try:
                    test_num = int(line[1:])
                    results[test_num] = line[0]
                    status = "PASS" if line[0] == 'P' else "FAIL"
                    log(f"hazard3 test {test_num:02d}: {status}")
                except ValueError:
                    log(f"unexpected line: {line!r}")
            else:
                print(f"[test] unexpected line: {line!r}")
    finally:
        ser.close()

    if not done:
        return False, f"Timeout after {timeout}s — received {len(results)} results"

    failures = [num for num, result in sorted(results.items()) if result == 'F']
    passes = [num for num, result in sorted(results.items()) if result == 'P']

    if failures:
        return False, (
            f"{len(failures)} test(s) failed: {failures}. "
            f"{len(passes)}/{len(results)} passed."
        )

    return True, f"All {len(passes)} tests passed"


if __name__ == "__main__":
    main(test)
