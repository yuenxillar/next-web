use proc_macro2::TokenStream;
use quote::format_ident;
use syn::ItemFn;

pub(crate) fn expand(attr: TokenStream, item_fn: ItemFn) -> TokenStream {
    super::guard::expand(
        attr,
        item_fn,
        format_ident!("check_roles"),
        format_ident!("check_any_roles"),
        "role",
    )
}
