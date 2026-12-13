#!/usr/bin/env python3
"""Linux TCP experiment: synthetic 48-byte commands at 60 Hz against a delayed-ACK peer.

No WebSocket, TLS, simulation, or internet latency is measured. TCP_QUICKACK=0 deliberately
exposes the buffering interaction. TCP_INFO counts transmitted data segments, so the bandwidth
tradeoff is visible alongside delivery latency. Uses only Python's standard library.
"""
import select
import socket
import statistics
import struct
import threading
import time


def trial(nodelay):
    samples = []
    errors = []
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()

        def receive():
            try:
                peer, _ = listener.accept()
                with peer:
                    peer.settimeout(5)
                    pending = b""
                    while True:
                        peer.setsockopt(socket.IPPROTO_TCP, socket.TCP_QUICKACK, 0)
                        data = peer.recv(4096)
                        if not data:
                            break
                        arrived = time.perf_counter_ns()
                        pending += data
                        while len(pending) >= 48:
                            sent = struct.unpack("!Q", pending[:8])[0]
                            samples.append((arrived - sent) / 1e6)
                            pending = pending[48:]
                    assert not pending
            except Exception as error:
                errors.append(error)

        receiver = threading.Thread(target=receive)
        receiver.start()
        with socket.create_connection(listener.getsockname(), timeout=5) as sender:
            sender.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, int(nodelay))
            started = time.perf_counter()
            for frame in range(90):
                deadline = started + frame / 60
                select.select([], [], [], max(0, deadline - time.perf_counter()))
                sender.sendall(struct.pack("!Q", time.perf_counter_ns()) + bytes(40))
            sender.shutdown(socket.SHUT_WR)
            receiver.join(timeout=10)
            assert not receiver.is_alive(), "receiver did not finish"
            if errors:
                raise errors[0]
            # Linux struct tcp_info: tcpi_data_segs_out, after the first 156 bytes.
            info = sender.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 192)
            segments = struct.unpack_from("=I", info, 156)[0]
    assert len(samples) == 90
    return samples, segments


if __name__ == "__main__":
    for enabled in (False, True):
        trials = [trial(enabled) for _ in range(3)]
        values = sorted(value for samples, _ in trials for value in samples)
        segments = sum(segments for _, segments in trials)
        print(
            f"TCP_NODELAY={enabled}: samples={len(values)}, "
            f"mean={statistics.mean(values):.3f} ms, p50={statistics.median(values):.3f} ms, "
            f"p95={values[int(.95 * (len(values) - 1))]:.3f} ms, max={max(values):.3f} ms, "
            f"application_bytes={len(values) * 48}, TCP_data_segments={segments}"
        )
