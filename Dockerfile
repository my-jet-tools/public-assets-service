FROM ubuntu:22.04

# The service keeps its content up to date by shelling out to `git`, so the binary itself plus
# what it needs to reach a remote have to be in the image: ca-certificates for https, and
# openssh-client for a `git@github.com:...` remote authenticated by a deploy key.
RUN apt-get update \
    && apt-get install -y --no-install-recommends git ca-certificates openssh-client \
    && rm -rf /var/lib/apt/lists/*

COPY ./target/release/public-assets-service ./target/release/public-assets-service
ENTRYPOINT ["./target/release/public-assets-service"]
