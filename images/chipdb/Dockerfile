# shortshift-chipdb — one device's nextpnr-xilinx chipdb, as an installable package
# (`shortshift chipdb install <part>`), instead of baking every device into the base image.
#
# Built with the same pins as the base image's chipdbs (stock nextpnr-xilinx f681eb3a's
# bbaexport.py + bbasm, prjxray-db 381966a7, nextpnr-xilinx-meta 491aefcc), so it is
# format-identical to them and to the opensstore fork's.
#
#   docker build --build-arg DEVICE=xc7k480tffg1156 -t shortshift-chipdb:xc7k480tffg1156 images/chipdb
#
# The image holds /chipdb/<DEVICE>.bin and /chipdb/<DEVICE>.sha256; the launcher copies
# them into the home. bbaexport on a large Kintex-7 takes several GB of memory.

FROM debian:trixie-slim AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
    g++ git ca-certificates libboost-program-options-dev libboost-filesystem-dev \
    python3 \
    && rm -rf /var/lib/apt/lists/*
ARG NEXTPNR_COMMIT=f681eb3aa519f6ed41670dd8a4b39f87e9fb5498
RUN git clone https://github.com/openXC7/nextpnr-xilinx.git /opt/npnr && \
    cd /opt/npnr && git checkout ${NEXTPNR_COMMIT} && \
    git submodule update --init --depth 1 xilinx/external/prjxray-db xilinx/external/nextpnr-xilinx-meta && \
    git -C xilinx/external/prjxray-db log -1 --format=%H | grep -q ^381966a7 && \
    git -C xilinx/external/nextpnr-xilinx-meta log -1 --format=%H | grep -q ^491aefcc && \
    g++ -O2 -std=c++17 -o /usr/local/bin/bbasm bba/main.cc \
        -lboost_program_options -lboost_filesystem
# DEVICE: the part without its speed grade (xc7k480tffg1156); bbaexport takes any grade
ARG DEVICE
RUN test -n "$DEVICE" && cd /opt/npnr && mkdir -p /chipdb && \
    python3 xilinx/python/bbaexport.py --device ${DEVICE}-1 --bba /tmp/${DEVICE}.bba && \
    bbasm -l /tmp/${DEVICE}.bba /chipdb/${DEVICE}.bin && rm /tmp/${DEVICE}.bba && \
    cd /chipdb && sha256sum ${DEVICE}.bin | cut -d' ' -f1 > ${DEVICE}.sha256

FROM scratch
COPY --from=build /chipdb/ /chipdb/
