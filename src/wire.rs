use anyhow::{Result, ensure};
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Serialize, de::DeserializeOwned};

pub async fn write(tx: &mut SendStream, data: &[u8]) -> Result<()> {
    tx.write_all(&u32::try_from(data.len())?.to_be_bytes())
        .await?;
    tx.write_all(data).await?;
    Ok(())
}

pub async fn read(rx: &mut RecvStream, limit: usize) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    rx.read_exact(&mut size).await?;
    let len = u32::from_be_bytes(size) as usize;
    ensure!(len <= limit, "Message too large");
    let mut bytes = vec![0; len];
    rx.read_exact(&mut bytes).await?;
    Ok(bytes)
}

pub async fn send(tx: &mut SendStream, value: &impl Serialize) -> Result<()> {
    write(tx, &serde_json::to_vec(value)?).await
}

pub async fn recv<T: DeserializeOwned>(rx: &mut RecvStream) -> Result<T> {
    Ok(serde_json::from_slice(&read(rx, 8192).await?)?)
}
