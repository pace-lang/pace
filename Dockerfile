# syntax=docker/dockerfile:1

ARG RUST_VERSION=1.100-alpine3.25
ARG ALPINE_VERSION=3.25

# Stage 1: Build the Pace compiler
FROM rust:${RUST_VERSION} AS builder

# Install build dependencies for Alpine (cmake/pkgconf/g++ for aws-lc-sys)
RUN apk add --no-cache musl-dev gcc g++ cmake pkgconf

WORKDIR /usr/src/pace

# Copy the source code
COPY . .

# Build the compiler in release mode with BuildKit caches
WORKDIR /usr/src/pace/compiler
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/usr/src/pace/compiler/target \
    cargo build --release --locked && \
    cp target/release/pace /usr/local/bin/pace

# Stage 2: Minimal runtime image
FROM alpine:${ALPINE_VERSION}

# Link the image to the repository
LABEL org.opencontainers.image.source=https://github.com/pace-lang/pace
LABEL org.opencontainers.image.description="Pace Programming Language Compiler"
LABEL org.opencontainers.image.licenses="MIT"

# Install gcc, musl dev headers, and libucontext needed for linking Pace programs
RUN apk add --no-cache gcc musl-dev libucontext-dev && \
    addgroup -S pace && \
    adduser -S -G pace -h /home/pace pace && \
    mkdir -p /workspace && \
    chown pace:pace /workspace

# Copy the compiled compiler binary and standard library from the builder stage
COPY --from=builder /usr/local/bin/pace /usr/local/bin/pace
COPY --from=builder /usr/src/pace/std /usr/local/share/pace/std
ENV PACE_STD_DIR=/usr/local/share/pace/std
# Keep $HOME writable when callers override UID via --user "$(id -u):$(id -g)"
ENV HOME=/tmp

# Set the working directory to where users will mount their code
WORKDIR /workspace

USER pace

# Set pace as the entrypoint so the container acts like the CLI tool
ENTRYPOINT ["pace"]
