//! Typed private calls. The original owner and caller's immutable request fence
//! are checked immediately before dispatch and after every success OR failure.
use super::*;
use kanto_client::{connection::ClientError, context_memory::original::MemoryOperationsConnection};

pub(super) enum Attempt<T> {
    NotDispatched(ClientError),
    Received(Result<T, ClientError>),
}
async fn validate(owner: &RequestOwner, current: &impl Fn() -> bool) -> Result<(), ClientError> {
    owner.revalidate().await?;
    if owner.current() && current() {
        Ok(())
    } else {
        Err(ClientError::StaleContext)
    }
}
macro_rules! read {
    ($name:ident($($arg:ident:$ty:ty),*) -> $result:ty, $method:ident) => {
        pub(super) async fn $name(owner:&RequestOwner, current:impl Fn()->bool, $($arg:$ty),*) -> Result<$result,ClientError> {
            validate(owner,&current).await?;
            let result=owner.endpoint()?.$method($($arg),*).await;
            validate(owner,&current).await.map_err(|_|ClientError::StaleContext)?;
            result
        }
    };
}
macro_rules! write {
    ($name:ident($($arg:ident:$ty:ty),*) -> $result:ty, $method:ident) => {
        pub(super) async fn $name(owner:&RequestOwner, current:impl Fn()->bool, $($arg:$ty),*) -> Attempt<$result> {
            if let Err(error)=validate(owner,&current).await { return Attempt::NotDispatched(error); }
            let endpoint=match owner.endpoint() {Ok(endpoint)=>endpoint,Err(error)=>return Attempt::NotDispatched(error)};
            let result=endpoint.$method($($arg),*).await;
            if validate(owner,&current).await.is_err() { return Attempt::Received(Err(ClientError::StaleContext)); }
            Attempt::Received(result)
        }
    };
}
read!(settings()->MemorySettingsSnapshot,context_memory_settings);
read!(descriptors()->Vec<EmbeddingDescriptor>,list_embedding_descriptors);
read!(records(chat:i64,query:String,after:Option<String>)->MemoryPage,inspect_context_memories);
read!(export(chat:i64,after:Option<String>)->String,export_context_memory);
read!(embedding_status(id:String)->kanto_contracts::memory::EmbeddingInitialization,inspect_context_embedding);
read!(file()->String,load_context_memory_file);
write!(submit(request:SubmitMemoryOperation)->MemoryOperationStatus,submit_memory_operation);
write!(initialize(id:String,revision:i64,descriptor:String)->kanto_contracts::memory::EmbeddingInitialization,initialize_context_embedding);
write!(save_file(expected:String,text:String)->(),save_context_memory_file);
