//! Typed groups of fields in the existing flat Tauri invocation.
//! Each field still uses Tauri's own CommandArg deserializer, including optional
//! fields and channels. No nested request object or additional JSON copy.
macro_rules! command_args {
    ($name:ident { $($field:ident: $ty:ty => $key:literal,)+ }) => {
        pub(crate) struct $name {
            $($field: $ty,)+
        }

        impl<'de, R: tauri::Runtime> tauri::ipc::CommandArg<'de, R> for $name {
            fn from_command(
                command: tauri::ipc::CommandItem<'de, R>,
            ) -> Result<Self, tauri::ipc::InvokeError> {
                Ok(Self {
                    $($field: tauri::ipc::CommandArg::from_command(
                        tauri::ipc::CommandItem { key: $key, ..command },
                    )?,)+
                })
            }
        }
    };
}
