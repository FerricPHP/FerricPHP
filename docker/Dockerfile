# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# FerricPHP in a container: `php`, `php-server`, `php-cgi` and `php-fpm`, serving the
# directory mounted at /app on port 8080. INSTALL.md, "Docker", shows how to use it.
#
#   docker build -f docker/Dockerfile -t ferricphp .
#
# A binary built already, on the same Ubuntu release, takes the place of the build stage (`dist` holds `php`):
#
#   docker build -f docker/Dockerfile -t ferricphp --build-context build=dist .

# Both stages are the same Ubuntu release: the binary loads the C libraries by the names
# they had where it was built (Debian's libjpeg, for one, has another).
ARG UBUNTU=26.04

FROM ubuntu:${UBUNTU} AS compile
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates clang curl mold pkg-config \
        libcurl4-openssl-dev libfreetype-dev libjpeg-dev libpng-dev libssl-dev \
        libwebp-dev libxpm-dev libzip-dev
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain none
ENV PATH=/root/.cargo/bin:$PATH
WORKDIR /src
COPY . .
RUN cargo build --release -p php-cli

FROM scratch AS build
COPY --from=compile /src/target/release/php /php

FROM ubuntu:${UBUNTU}
LABEL org.opencontainers.image.title="FerricPHP" \
      org.opencontainers.image.description="PHP 8.5 in Rust, with its web server" \
      org.opencontainers.image.source="https://github.com/FerricPHP/FerricPHP" \
      org.opencontainers.image.licenses="BSD-3-Clause"
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates libcurl4t64 libfreetype6 libjpeg8 libpng16-16t64 libssl3t64 \
        libwebp7 libwebpdemux2 libxpm4 libzip5 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /php /usr/local/bin/php
# One executable, which goes by the name it is called by.
RUN ln -s php /usr/local/bin/php-server \
    && ln -s php /usr/local/bin/php-cgi \
    && ln -s php /usr/local/bin/php-fpm
COPY LICENSE THIRD_PARTY.md /usr/share/doc/ferricphp/
COPY LICENSES /usr/share/doc/ferricphp/LICENSES
COPY docker/entrypoint.sh /usr/local/bin/ferricphp-entrypoint
WORKDIR /app
EXPOSE 8080
ENTRYPOINT ["ferricphp-entrypoint"]
CMD ["php-server", "-l", "0.0.0.0:8080"]
