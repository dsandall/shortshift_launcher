# shortshift-base — what every open toolchain image shares, so a user who installs both
# openxc7 and opensstore downloads it once. Runtime only: no compilers.
#
#   prjxray tools      xc7frames2bit, xc7patch, fasm2frames (+ prjxray python) @ c9f02d85
#   python-fasm        @ ffafe821
#   prjxray-db         @ 381966a7 and nextpnr-xilinx-meta @ 491aefcc, under
#                      /usr/share/nextpnr-xilinx/external (the same pins as both nextpnr builds);
#                      artix7 + kintex7 only, the families shortshift supports.
#                      Its readers: the legacy engines (openxc7-legacy, opensstore legacy)
#                      and the STA add-on; the himbaechel images carry their own db.
#   no chipdbs         those are per-device packages (images/chipdb, `shortshift chipdb
#                      install <part>`), built with the same pins; builds mount them at
#                      /opt/chipdb
#   sim + flash        iverilog, verilator (+ g++, which it compiles models with), openFPGALoader
#   firmware           riscv64-unknown-elf gcc + binutils (Debian; -march=rv32i -mabi=ilp32
#                      builds the examples' bare-metal firmware, `shortshift run -- make -C firmware`)
#   editor tooling     slang-server v0.3.1 (`shortshift lsp slang`), graphviz (`shortshift view`)
#   runtime libs       boost 1.83, tcl, readline, ffi, python 3.13 + fasm2frames' packages
#
# Toolchain images build yosys and nextpnr in their own trixie stages and finish
# `FROM` this image.

FROM debian:trixie-slim AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake ninja-build pkg-config git ca-certificates \
    libboost-all-dev rapidjson-dev libtbb-dev tcl-dev libreadline-dev libffi-dev zlib1g-dev \
    python3 python3-dev python3-pip python3-numpy python3-yaml \
    default-jdk-headless uuid-dev \
    && rm -rf /var/lib/apt/lists/*

# ── prjxray (xc7frames2bit, xc7patch, fasm2frames) ──
FROM build AS build-prjxray
ARG PRJXRAY_COMMIT=c9f02d8576042325425824647ab5555b1bc77833
RUN git clone --recursive https://github.com/f4pga/prjxray.git /opt/prjxray-src && \
    cd /opt/prjxray-src && \
    git fetch --depth 1 origin ${PRJXRAY_COMMIT} && \
    git checkout ${PRJXRAY_COMMIT} && \
    sed -i '/#include <absl\/types\/span.h>/a #include <cstdint>' \
        lib/include/prjxray/memory_mapped_file.h && \
    mkdir build && cd build && \
    cmake -DCMAKE_INSTALL_PREFIX=/usr/local -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
          -DBUILD_XC7=ON -DBUILD_XC7P=OFF .. && \
    make -j$(nproc) xc7frames2bit xc7patch && \
    mkdir -p /out/bin /out/py && \
    cp tools/xc7frames2bit tools/xc7patch /out/bin/ && \
    cp -r /opt/prjxray-src/prjxray /opt/prjxray-src/utils /out/py/ && \
    install -m 0755 /opt/prjxray-src/utils/fasm2frames.py /out/bin/fasm2frames

# ── python-fasm (antlr C++ parser; the JDK runs antlr at build time only) ──
FROM build AS build-fasm
ARG FASM_COMMIT=ffafe821bae68637fe46e36bcfd2a01b97cdf6f2
RUN git clone --depth 100 https://github.com/chipsalliance/fasm.git /opt/fasm-src && \
    cd /opt/fasm-src && git checkout ${FASM_COMMIT} && \
    git submodule update --init --recursive && \
    pip3 install --no-cache-dir --break-system-packages . && \
    mkdir -p /out/bin /out/py && cp /usr/local/bin/fasm* /out/bin/ && \
    cp -r /usr/local/lib/python3.13/dist-packages/fasm /out/py/

# ── prjxray-db + nextpnr-xilinx-meta at the nextpnr pins (chipdbs are packages: images/chipdb) ──
FROM build AS build-chipdb
ARG NEXTPNR_COMMIT=f681eb3aa519f6ed41670dd8a4b39f87e9fb5498
RUN git clone https://github.com/openXC7/nextpnr-xilinx.git /opt/npnr && \
    cd /opt/npnr && git checkout ${NEXTPNR_COMMIT} && \
    git submodule update --init --depth 1 xilinx/external/prjxray-db xilinx/external/nextpnr-xilinx-meta && \
    git -C xilinx/external/prjxray-db log -1 --format=%H | grep -q ^381966a7 && \
    git -C xilinx/external/nextpnr-xilinx-meta log -1 --format=%H | grep -q ^491aefcc && \
    mkdir -p /out/external && \
    cp -r xilinx/external/prjxray-db xilinx/external/nextpnr-xilinx-meta /out/external/ && \
    rm -rf /out/external/*/.git /out/external/prjxray-db/.github \
           /out/external/prjxray-db/spartan7 /out/external/prjxray-db/zynq7 && \
    test -d /out/external/prjxray-db/artix7/xc7a50t && test -d /out/external/prjxray-db/kintex7/xc7k480t

# ── editor LSP: upstream release, shared by every toolchain (no host install) ──
FROM debian:trixie-slim AS slang
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && case "${TARGETARCH:-$(dpkg --print-architecture)}" in \
       amd64) arch=x64; sha=5162701e675e5b2cc8b43eab1b98a2af8bc2081667fc80d07aa971866bc9b867 ;; \
       arm64) arch=arm64; sha=5cd14dc98e92a622f4627677cc6029f328aed1b8d221a0495fcb4156676264c3 ;; \
       *) exit 1 ;; esac \
    && curl -fL "https://github.com/hudson-trading/slang-server/releases/download/v0.3.1/slang-server-linux-${arch}.tar.gz" -o /tmp/slang.tar.gz \
    && echo "$sha  /tmp/slang.tar.gz" | sha256sum -c - \
    && mkdir /out && tar -xzf /tmp/slang.tar.gz -C /out

# ── runtime ──
FROM debian:trixie-slim
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    libboost-program-options1.83.0 libboost-iostreams1.83.0 libboost-python1.83.0 \
    libboost-thread1.83.0 libboost-regex1.83.0 libboost-filesystem1.83.0 \
    libtcl8.6 libreadline8t64 libffi8 zlib1g libtbb12 libgomp1 \
    python3 libpython3.13 python3-numpy python3-yaml python3-pip \
    make iverilog verilator g++ openfpgaloader ca-certificates graphviz \
    gcc-riscv64-unknown-elf binutils-riscv64-unknown-elf \
    && pip3 install --no-cache-dir --break-system-packages \
       textX pyjson5 simplejson intervaltree more-itertools arpeggio \
    && apt-get purge -y python3-pip && apt-get autoremove -y \
    && rm -rf /var/lib/apt/lists/* /root/.cache
COPY --from=slang /out/slang-server /usr/local/bin/slang-server
COPY slang-server.LICENSE /usr/share/doc/slang-server/LICENSE
COPY --from=build-prjxray /out/bin/ /usr/local/bin/
COPY --from=build-prjxray /out/py/ /usr/local/lib/python3.13/dist-packages/
COPY --from=build-fasm /out/bin/ /usr/local/bin/
COPY --from=build-fasm /out/py/ /usr/local/lib/python3.13/dist-packages/
COPY --from=build-chipdb /out/external/ /usr/share/nextpnr-xilinx/external/
ENV PRJXRAY_DB_DIR=/usr/share/nextpnr-xilinx/external/prjxray-db
ENV PYTHONPATH=/usr/share/nextpnr-xilinx/python
RUN slang-server --version && dot -V && fasm2frames --help >/dev/null && python3 -c "import fasm, prjxray" && \
    riscv64-unknown-elf-gcc --version >/dev/null && mkdir -p /opt/chipdb
WORKDIR /work
ENTRYPOINT ["/bin/bash", "-c"]
