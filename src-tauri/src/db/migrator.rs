// Migrations and their checksums.
//
// sqlx identifies an applied migration by the SHA-384 of the bytes of its .sql file and
// refuses to open a database when they differ, even if only a comment or the line
// endings changed. Both have happened here, so the differences known to be harmless are
// recognised and the stored checksum is brought up to date.
use sha2::{Digest, Sha384};
use sqlx::{migrate::Migration, SqlitePool};

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./src/db/migrations");

// Earlier texts of migrations whose comments were translated on 2026-08-01; the SQL is
// the same. Beginnings of the checksums: with LF and with CRLF line endings.
const EARLIER: &[(i64, &str, &str)] = &[
    (2, "7384247d65bf1c4f", "6a45a707b7c1f037"),
    (4, "b695dbf1079d1280", "6678c22573d989e0"),
    (7, "af00dea7f944a9a1", "935bd0d72536f431"),
    (8, "5e8e20cecee8de26", "2f53001b1d0e63b9"),
    (9, "51419aaf1be7f825", "d83376d3edcd35e2"),
    (10, "1ce40bb2fa970436", "c7281e949ca9c9a1"),
    (11, "beab1b40fedd3109", "f4e3962dece5c8fd"),
    (12, "8da271b97eb6c36e", "bfdbe5ea994b798b"),
    (13, "a9fd020bf8dce982", "6df71ec08b38bec9"),
    (14, "77059f5fece39f5f", "7931a1ddffb74258"),
    (15, "83c536762b22300d", "29fbf43a4325bc08"),
    (16, "90d49b239fcbac8e", "20a611630139aa47"),
    (25, "2ab5e386f245995d", "a562736995da5e7a"),
    (26, "74a7447f63f2a487", "812709a0b645f90a"),
    (27, "0fec56d23f66d551", "6b9d48842af33238"),
    (28, "f52256596c875b85", "0b91b2233aef9ddc"),
    (29, "6f88ff64ef06600f", "e311cd8064a23502"),
    (30, "856b43ff3b43abda", "4854f981887eb078"),
    (31, "439b20ea18cfe67c", "541dec5a79efe921"),
];

fn short_hex(checksum: &[u8]) -> String {
    checksum.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Whether a stored checksum belongs to this very migration, give or take line endings
/// and comments.
pub fn same_migration(m: &Migration, checksum: &[u8]) -> bool {
    if checksum == m.checksum.as_ref() {
        return true;
    }
    let lf = m.sql.replace("\r\n", "\n");
    let hex = short_hex(checksum);
    checksum == Sha384::digest(lf.as_bytes()).as_slice()
        || checksum == Sha384::digest(lf.replace('\n', "\r\n").as_bytes()).as_slice()
        || EARLIER.iter().any(|(v, a, b)| *v == m.version && (hex == *a || hex == *b))
}

pub async fn applied_migrations(pool: &SqlitePool) -> Vec<(i64, Vec<u8>)> {
    // No such table means no migrations ran there; the app will run them itself.
    sqlx::query_as("SELECT version, checksum FROM _sqlx_migrations")
        .fetch_all(pool)
        .await
        .unwrap_or_default()
}

/// Gives a database the checksums this build expects. A migration that really differs is
/// left alone, and sqlx then refuses the database, as it should.
pub async fn adopt_checksums(pool: &SqlitePool) -> Result<(), sqlx::Error> {
    for (version, checksum) in applied_migrations(pool).await {
        let Some(m) = MIGRATOR.iter().find(|m| m.version == version) else { continue };
        if checksum != m.checksum.as_ref() && same_migration(m, &checksum) {
            sqlx::query("UPDATE _sqlx_migrations SET checksum = ? WHERE version = ?")
                .bind(m.checksum.as_ref())
                .bind(version)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // An applied migration is never edited, comments included: existing databases would
    // stop opening. A new migration adds a line here. If an old one had to change, put
    // its previous checksum into EARLIER.
    #[test]
    fn applied_migrations_are_not_edited() {
        const PINNED: &[(i64, &str)] = &[
            (1, "236b9d8f48b5c806"),
            (2, "b5093dee8daea1f2"),
            (3, "dd2730915cb92d74"),
            (4, "6875e5819d7672ec"),
            (5, "9e4a8a2070ae312f"),
            (6, "c47c9982220377e4"),
            (7, "a628e08973fc41ca"),
            (8, "e4641216ea863183"),
            (9, "572b22a335529b94"),
            (10, "4ef8eac3a709d610"),
            (11, "2936d1fa7675b3bc"),
            (12, "2666d7e51e37f461"),
            (13, "c5ab6a70ddf8d53c"),
            (14, "73b557880a792887"),
            (15, "04d7e5949a181b16"),
            (16, "dabc9c8801050816"),
            (17, "c4d408728c5dd0c3"),
            (18, "a08fca19305896b2"),
            (19, "b52e4eeb10d4b159"),
            (20, "91bbcfc697af6429"),
            (21, "a1d70dec185c8eb8"),
            (22, "4331477c784a8eda"),
            (23, "25b12be2d7e7fdd8"),
            (24, "be3f0469d87c992a"),
            (25, "1f27700dcd9f7bf8"),
            (26, "345be8768a22a7a6"),
            (27, "d5bf82768930b763"),
            (28, "2acb06305c259c17"),
            (29, "203707a797f8e9fb"),
            (30, "87acf40d3229dc43"),
            (31, "907394940d6a4aad"),
            (32, "d7b3d738dcf38545"),
            (33, "bbf600dc31d44d92"),
            (34, "387a95579fc817a9"),
            (35, "c97db8ba6167afc7"),
            (36, "ec26ca294e9ed4c6"),
            (37, "9db01f69e903ebba"),
            (38, "6df57a97c1bf638f"),
        ];
        let actual: Vec<(i64, String)> = MIGRATOR.iter()
            .map(|m| (m.version, short_hex(&Sha384::digest(m.sql.replace("\r\n", "\n").as_bytes()))))
            .collect();
        let pinned: Vec<(i64, String)> = PINNED.iter().map(|(v, h)| (*v, h.to_string())).collect();
        assert_eq!(actual, pinned);
    }

    #[test]
    fn a_really_different_migration_is_not_recognised() {
        let m = MIGRATOR.iter().find(|m| m.version == 2).unwrap();
        assert!(!same_migration(m, &[0; 48]));
        // The earlier text of another migration does not fit either.
        let bytes: Vec<u8> = (0..8).map(|i| u8::from_str_radix(&EARLIER[1].1[i * 2..i * 2 + 2], 16).unwrap()).collect();
        assert!(!same_migration(m, &bytes));
    }
}
