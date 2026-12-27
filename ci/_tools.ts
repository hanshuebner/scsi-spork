// What scsi-spork's pipelines share.
import type { Context } from "https://code.netzhansa.com/pipeline.ts";

export const chips = {
  rp2040: { elf: "target/thumbv6m-none-eabi/release/spork", target: "thumbv6m-none-eabi", build: "fw-rp2040" },
  rp2350: { elf: "target/thumbv8m.main-none-eabihf/release/spork", target: "thumbv8m.main-none-eabihf", build: "fw-rp2350" },
};
export type Chip = keyof typeof chips;
export const allChips = Object.keys(chips) as Chip[];

const home = () => Deno.env.get("HOME")!;

/**
 * The Rust compiler of every build. A new one changes the firmware's code,
 * timing and stack depths: raise it in a commit of its own and look at the
 * rig's results before the next release.
 */
const rustVersion = "1.100.1";

/** Installs the Rust compiler with these targets and components. */
export async function rust({ $, retry, temp }: Context, add: { targets?: string[]; components?: string[] } = {}): Promise<void> {
  Deno.env.set("PATH", `${home()}/.cargo/bin:${Deno.env.get("PATH")}`);
  Deno.env.set("RUSTUP_TOOLCHAIN", rustVersion);
  if (!await $`which rustup`.ok()) {
    await retry(3, async () => await $`curl --proto =https --tlsv1.2 -sSfo ${temp}/rustup.sh https://sh.rustup.rs`);
    await $`sh ${temp}/rustup.sh -y --profile minimal --default-toolchain none`;
  }
  const { targets = [], components = [] } = add;
  await retry(3, async () => await $`rustup toolchain install ${rustVersion} --profile minimal ${targets.flatMap((t) => ["--target", t])} ${components.flatMap((c) => ["--component", c])}`);
}

/** Runs `cargo test` and records every test. */
export async function cargoTest({ $, test }: Context, ...args: string[]): Promise<void> {
  const failed: string[] = [];
  const code = await $`cargo test --locked ${args}`.lines((line) => {
    console.log(line);
    const m = line.match(/^test (.+?)(?: - should panic)? \.\.\. (ok|FAILED|ignored)/);
    if (!m) return;
    test(m[1], ({ ok: "passed", FAILED: "failed", ignored: "skipped" } as const)[m[2] as "ok" | "FAILED" | "ignored"]);
    if (m[2] === "FAILED") failed.push(m[1]);
  });
  if (code) throw new Error(failed.length ? `${failed.length} tests failed: ${failed.slice(0, 5).join(", ")}` : "cargo test failed");
}

/** The version of the firmware in Cargo.toml. */
export async function firmwareVersion({ $ }: Context): Promise<string> {
  const { packages } = JSON.parse(await $`cargo metadata --no-deps --format-version 1`.text());
  return packages.find((p: { name: string }) => p.name === "spork-firmware").version;
}

/** Python with the package that signs images. */
export async function signingPython({ $, temp, retry }: Context): Promise<string> {
  await $`python3 -m venv ${temp}/python`;
  await retry(3, async () => await $`${temp}/python/bin/pip install -q cryptography`);
  return `${temp}/python/bin/python`;
}

/** Builds the manual's web site into docs/manual/book. */
export async function manual({ $ }: Context): Promise<void> {
  if (!await $`which mdbook`.ok()) await $`cargo install mdbook --locked --version 0.4.52`;
  await $`python3 tools/check-manual-links.py`;
  await $`mdbook build docs/manual`;
  // mdBook only warns when a preprocessor fails: the requirements must be there.
  await Deno.stat("docs/manual/book/requirements/configuration-files.html");
}

const hosts = {
  "outpost.netzhansa.com": "[outpost.netzhansa.com]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE41kYCtseXJI/f+xfcHL92R95mcShg258KcqLMsXlVK",
  "code.netzhansa.com": "code.netzhansa.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAACAQDEHhbpBMwEBancF4jsA6flNUotrkhqtKivzN2Y07OrHEmXyCf/ybEyGCMBIByfc//QJk9mRR39OWceJ0uKjtJAa5jQaZk2OExZZ+UxLA3Bsenk8VWaSKjZZdz+y4ORQJQEl5YJT8LeOfLpuvoy+TUnQfLn6cEQbMlpvIq8vKDuQjEyUSKsRjtwSuDC4o1C/AaYSUTwUxbaznIMb8JqnRkYXjGrInS6D0hXWFngz16Jt81KKA5dM76uQ+Pg6VLShwqhdyaeZZ9N7msZbr0uEuMAoo7JWaOexC988LiYPpCfCjcUdmdU9sxO/vC814gbf5mmaLdRKw3N9sLPgYddF5iMeyRbt6MK5TBpx+uN3L4PXI2OvqiwiXzd7HbDuOltc+7Z/GTqIycj/0GAGb9a+PQWHwCRoqgEItjUP0QUfbdnWQR2xazmDDDFAv5PWuf6GLefZEPm6dv6TqTd9WLkUXOvTASexPEP0e6DCaGjK9h8/wi5quipZnyaH891DJ9WsoaFke5fojAIlYx5hJYbUhooYJgw3RI93hWY6IOyR2xCPmgtiVMj6UCWZwD4z5mVFwbYaXvQcyGl0kCuxmq4bbFE3NjaG/QuD0s/5b+lRbQHTr9n8gzai2FrxLOEsDGx2MM+5CrRKj8/quDOhyK6Uqc40MVPme+VqC/J6Q21tVWj0Q==",
};

/** The ssh command that reaches a host, known by its key, with a private key. */
export async function ssh({ temp }: Context, host: keyof typeof hosts, key: string): Promise<string> {
  await Deno.writeTextFile(`${temp}/key`, key.trimEnd() + "\n", { mode: 0o600 });
  await Deno.writeTextFile(`${temp}/known_hosts`, hosts[host] + "\n");
  const port = hosts[host].match(/^\[.*\]:(\d+)/)?.[1] ?? "22";
  return `ssh -p ${port} -i ${temp}/key -o IdentitiesOnly=yes -o UserKnownHostsFile=${temp}/known_hosts -o StrictHostKeyChecking=yes`;
}
