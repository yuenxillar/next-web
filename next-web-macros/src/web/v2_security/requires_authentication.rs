use proc_macro2::TokenStream;
use quote::format_ident;
use syn::ItemFn;

pub(crate) fn expand(item_fn: ItemFn) -> TokenStream {
    super::guard::expand_without_values(item_fn, format_ident!("check_authenticated"))
}
