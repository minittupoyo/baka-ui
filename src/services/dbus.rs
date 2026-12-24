use std::{collections::HashMap, num::NonZeroUsize, time::Duration};

use anyhow::Result;
use futures::{FutureExt as _, StreamExt as _, stream};
use gpui::BackgroundExecutor;
use zbus::{Connection, MatchRule, MessageStream, message::Type};

pub use zbus::wire::{OwnedVariant, Variant};

pub type Properties = HashMap<String, OwnedVariant>;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

pub async fn properties(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> Result<Properties> {
    let reply = connection
        .call_method(
            Some(destination),
            path,
            Some(PROPERTIES),
            "GetAll",
            &(interface,),
        )
        .await?;
    Ok(reply.body().deserialize()?)
}

pub async fn set_property(
    connection: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
    name: &str,
    value: Variant<'_>,
) -> Result<()> {
    connection
        .call_method(
            Some(destination),
            path,
            Some(PROPERTIES),
            "Set",
            &(interface, name, value),
        )
        .await?;
    Ok(())
}

pub fn take<T>(properties: &mut Properties, name: &str) -> Option<T>
where
    T: TryFrom<Variant<'static>>,
{
    T::try_from(Variant::from(properties.remove(name)?)).ok()
}

/// 一致するシグナルをまとめて待つ
pub struct Changes {
    streams: stream::SelectAll<MessageStream>,
}

impl Changes {
    pub async fn new(
        connection: &Connection,
        rules: impl IntoIterator<Item = MatchRule<'static>>,
    ) -> Result<Self> {
        let mut streams = stream::SelectAll::new();
        for rule in rules {
            streams.push(
                MessageStream::for_match_rule(rule, connection, NonZeroUsize::new(64)).await?,
            );
        }
        Ok(Self { streams })
    }

    /// 接続が切れたらfalse
    pub async fn next(&mut self, executor: &BackgroundExecutor) -> bool {
        if self.streams.next().await.is_none() {
            return false;
        }
        executor.timer(Duration::from_millis(100)).await;
        while let Some(Some(_)) = self.streams.next().now_or_never() {}
        true
    }
}

pub fn signals(sender: Option<&'static str>) -> zbus::match_rule::Builder<'static> {
    let rule = MatchRule::builder().msg_type(Type::Signal);
    match sender {
        Some(sender) => rule.sender(sender),
        None => rule,
    }
}
